//! Run a script file: `cargo run --release --example js -- file.js`
use pwb::js::heap::{Kind, Val};
use pwb::js::Vm;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    std::thread::Builder::new().stack_size(512 << 20).spawn(move || {
        let mut vm = Vm::new();
        let g = vm.global;
        vm.fns(g, &[("print", 1, |v, a| { let l: Vec<String> = v.args(a).into_iter().map(|x| v.show(x, 0)).collect(); println!("{}", l.join(" ")); Ok(Val::Undef) }, 0)]);
        for f in &a {
            let src = if f == "-e" { a[1].clone() } else { std::fs::read_to_string(f).expect("read") };
            let r = vm.run_script(&src, f);
            if let Err(e) = r { let t = vm.describe(e); println!("{t}"); std::process::exit(1); }
            let _ = vm.run_jobs();
            for p in std::mem::take(&mut vm.unhandled) { if let Kind::Promise(x) = &vm.h.o(p).kind { let e = x.val; let t = vm.describe(e); println!("Unhandled: {t}"); } }
            if f == "-e" { if let Ok(v) = r { println!("{}", vm.show(v, 0)); } break; }
        }
    }).expect("thread").join().expect("run");
}
