//! Grade the engine against the official suite: `cargo run --release --example test262 -- <checkout> [path part]`
use pwb::js::heap::{Kind, Val};
use pwb::js::{Host, Vm};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const SKIP: &[&str] = &["Temporal", "ShadowRealm", "Atomics", "Atomics.pause", "Atomics.waitAsync", "SharedArrayBuffer", "decorators", "source-phase-imports", "source-phase-imports-module-source", "import-defer", "cross-realm", "explicit-resource-management", "IsHTMLDDA", "tail-call-optimization", "legacy-regexp", "json-parse-with-source", "Float16Array", "import-text", "import-bytes", "uint8array-base64", "Math.sumPrecise", "upsert", "immutable-arraybuffer", "nonextensible-applies-to-private", "iterator-sequencing", "joint-iteration", "Error.isError", "RegExp.escape", "await-dictionary", "error-stack-accessor", "canonical-tz", "host-gc-required", "rab-gsab-x"];
struct H;
impl Host for H {
    fn module(&mut self, name: &str, from: &str) -> Result<(String, Option<String>), String> {
        let p = Path::new(from).parent().unwrap_or(Path::new("")).join(name.trim_start_matches("./"));
        let p = std::fs::canonicalize(&p).unwrap_or(p);
        Ok((p.display().to_string(), std::fs::read_to_string(&p).ok()))
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any { self }
}
fn walk(p: &Path, out: &mut Vec<PathBuf>) { if p.is_dir() { let mut l: Vec<_> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().path()).collect(); l.sort(); l.iter().for_each(|p| walk(p, out)); } else if p.extension().is_some_and(|e| e == "js") && !p.to_string_lossy().contains("_FIXTURE") { out.push(p.into()); } }
fn list(meta: &str, key: &str) -> Vec<String> {
    let Some(i) = meta.find(&format!("\n{key}:")) else { return vec![] };
    let rest = &meta[i + key.len() + 2..];
    if let Some(r) = rest.trim_start_matches(' ').strip_prefix('[') { return r[..r.find(']').unwrap_or(0)].split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(); }
    rest.lines().skip(1).take_while(|l| l.trim_start().starts_with("- ")).map(|l| l.trim_start()[2..].trim().to_string()).collect()
}
fn run(vm: &mut Vm, src: &str, path: &str, module: bool, async_: bool, harness: &[String], strict: bool) -> Result<(), (String, bool)> {
    let bad = |vm: &mut Vm, e| { let parse = matches!(e, Val::Obj(o) if vm.h.o(o).proto == vm.p.errors[2]); let t = vm.describe(e); (t, parse) };
    vm.host = Some(Box::new(H));
    let g = vm.global;
    let out = vm.new_obj();
    let log = vm.array(vec![]);
    let key = vm.h.atom("%log"); vm.h.add(g, key, log, 7);
    vm.fns(g, &[("print", 1, |v, a| { let key = v.h.atom("%log"); let l = v.get(v.global, key)?; let s = v.arg(a, 0); let push = v.h.atom("push"); let s = v.to_string(s)?; let s = v.text(&s); v.invoke(l, push, &[s]) }, 0)]);
    vm.fns(out, &[("detachArrayBuffer", 1, |v, a| { if let Val::Obj(o) = v.arg(a, 0) { if let Kind::Buffer(b, _, d) = &mut v.h.m(o).kind { b.clear(); *d = true; } } Ok(Val::Null) }, 0), ("evalScript", 1, |v, a| { let s = v.arg(a, 0); let s = v.to_string(s)?; v.run_script(&s, "evalScript") }, 0), ("gc", 0, |v, _| { v.gc(); Ok(Val::Undef) }, 0)]);
    let key = vm.h.atom("global"); vm.h.add(out, key, Val::Obj(g), 7);
    let key = vm.h.atom("$262"); vm.h.add(g, key, Val::Obj(out), 5);
    for h in harness { vm.run_script(h, "harness").map_err(|e| bad(vm, e))?; }
    if module { let p = vm.run_module(Some(src), path).map_err(|e| bad(vm, e))?; vm.run_jobs().map_err(|e| bad(vm, e))?; if let Kind::Promise(x) = &vm.h.o(p).kind { if x.st == pwb::js::heap::Pst::Failed { let e = x.val; return Err(bad(vm, e)); } if x.st == pwb::js::heap::Pst::Pending && !async_ { return Err(("module never finished".into(), false)); } } }
    else { let s = if strict { format!("\"use strict\";\n{src}") } else { src.to_string() }; vm.run_script(&s, path).map_err(|e| bad(vm, e))?; vm.run_jobs().map_err(|e| bad(vm, e))?; }
    if async_ { let l = vm.list(log).unwrap_or_default(); let l: Vec<String> = l.into_iter().map(|x| vm.show(x, 0)).collect(); if !l.iter().any(|x| x == "Test262:AsyncTestComplete") { return Err((l.first().cloned().unwrap_or("async test never finished".into()), false)); } }
    Ok(())
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let root = PathBuf::from(&a[0]);
    let mut files = vec![];
    for d in ["test/language", "test/built-ins", "test/annexB"] { walk(&root.join(d), &mut files); }
    if let Some(f) = a.get(1) { files.retain(|p| p.to_string_lossy().contains(f.as_str())); }
    std::panic::set_hook(Box::new(|_| {}));
    let files = Arc::new(files);
    let next = Arc::new(AtomicUsize::new(0));
    let results = Arc::new(Mutex::new(vec![]));
    let mut hs = vec![];
    for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get()) {
        let (files, next, results, root) = (files.clone(), next.clone(), results.clone(), root.clone());
        hs.push(std::thread::Builder::new().stack_size(1 << 30).spawn(move || {
            let mut cache: HashMap<String, String> = HashMap::new();
            let start = std::time::Instant::now();
            let due = Arc::new(AtomicU64::new(u64::MAX));
            let flag: Arc<Mutex<Arc<AtomicU8>>> = Default::default();
            { let (due, flag) = (due.clone(), flag.clone()); std::thread::spawn(move || loop { std::thread::sleep(std::time::Duration::from_millis(200)); if start.elapsed().as_millis() as u64 > due.load(Ordering::Relaxed) { flag.lock().unwrap().store(1, Ordering::Relaxed); } }); }
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(p) = files.get(i) else { break };
                let Ok(src) = std::fs::read_to_string(p) else { continue };
                let meta = src.find("/*---").map_or("", |s| &src[s..src.find("---*/").unwrap_or(src.len())]).replace('\r', "\n");
                let name = p.strip_prefix(&root).unwrap().display().to_string();
                let feats = list(&meta, "features");
                if feats.iter().any(|f| SKIP.contains(&f.as_str())) || meta.contains("createRealm") || src.contains("createRealm") || src.contains("$262.agent") { results.lock().unwrap().push((name, 2, String::new())); continue; }
                let flags = list(&meta, "flags");
                let has = |f: &str| flags.iter().any(|x| x == f);
                let neg = meta.find("\nnegative:").map(|i| { let r = &meta[i..]; let get = |k: &str| r.find(k).map_or("", |j| r[j + k.len()..].lines().next().unwrap_or("").trim()).to_string(); (get("phase:"), get("type:")) });
                let mut inc = vec![];
                if !has("raw") { inc.extend(["assert.js".to_string(), "sta.js".into()]); if has("async") { inc.push("doneprintHandle.js".into()); } inc.extend(list(&meta, "includes")); }
                let harness: Vec<String> = inc.iter().map(|n| cache.entry(n.clone()).or_insert_with(|| std::fs::read_to_string(root.join("harness").join(n)).unwrap_or_default()).clone()).collect();
                let modes: &[bool] = if has("onlyStrict") { &[true] } else if has("noStrict") || has("raw") || has("module") { &[false] } else { &[false, true] };
                if std::env::var("TRACE").is_ok() { eprintln!("{name}"); }
                let mut fail = String::new();
                for &strict in modes {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let mut vm = Vm::new();
                        *flag.lock().unwrap() = vm.stop.clone();
                        due.store(start.elapsed().as_millis() as u64 + 20000, Ordering::Relaxed);
                        run(&mut vm, &src, &p.display().to_string(), has("module"), has("async"), &harness, strict)
                    }));
                    due.store(u64::MAX, Ordering::Relaxed);
                    fail = match (r, &neg) {
                        (Err(e), _) => format!("PANIC {}", e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()),
                        (Ok(Ok(())), None) => String::new(),
                        (Ok(Ok(())), Some(n)) => format!("should have thrown {}", n.1),
                        (Ok(Err((e, _))), None) => e,
                        (Ok(Err((e, _))), Some(n)) => if e.starts_with(&n.1) { String::new() } else { format!("wanted {}, got {e}", n.1) },
                    };
                    if !fail.is_empty() { if strict { fail = format!("[strict] {fail}"); } break; }
                }
                results.lock().unwrap().push((name, fail.is_empty() as u8, fail));
            }
        }).unwrap());
    }
    for h in hs { let _ = h.join(); }
    let mut r = std::mem::take(&mut *results.lock().unwrap());
    r.sort();
    let (pass, skip) = (r.iter().filter(|x| x.1 == 1).count(), r.iter().filter(|x| x.1 == 2).count());
    let mut groups: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (n, s, _) in &r { if *s == 2 { continue; } let g = n.split('/').skip(1).take(3).collect::<Vec<_>>().join("/"); let e = groups.entry(g).or_default(); e.0 += (*s == 1) as usize; e.1 += 1; }
    for (n, s, e) in &r { if *s == 0 { println!("FAIL {n}: {}", e.lines().next().unwrap_or("")); } }
    let mut g: Vec<_> = groups.into_iter().filter(|x| x.1 .0 < x.1 .1).collect();
    g.sort_by_key(|x| std::cmp::Reverse(x.1 .1 - x.1 .0));
    for (n, (p, t)) in g.iter().take(45) { println!("{n}: {p}/{t}"); }
    println!("passed {pass} of {} run ({:.2}%), {skip} skipped", r.len() - skip, 100.0 * pass as f64 / (r.len() - skip).max(1) as f64);
}
