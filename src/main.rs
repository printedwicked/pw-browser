use pwb::css::Viewport;
use pwb::dom::{Dom, NodeData};
use pwb::{html, style};
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(windows)]
    if args.get(1).map_or(false, |a| a == "snap") && args.len() > 3 {
        // Open a page in a real window, save a picture of it, and close.
        pwb::win::run(Some(&args[2]), Some(&args[3]));
        return;
    }
    #[cfg(windows)]
    if args.get(1).map_or(false, |a| a == "check") && args.len() > 2 {
        std::process::exit(pwb::win::private::check(&args[2]));
    }
    #[cfg(windows)]
    if args.get(1).map_or(false, |a| a == "film") && args.len() > 2 {
        std::process::exit(pwb::win::try_film(&args[2], args.get(3).map(String::as_str)));
    }
    #[cfg(windows)]
    if args.get(1).map_or(false, |a| a == "zim") {
        std::process::exit(pwb::win::grab::command(&args[2..]));
    }
    #[cfg(windows)]
    if args.get(1).map_or(false, |a| a == "drive") {
        std::process::exit(pwb::win::drive::command(&args[2..].join(" ")));
    }
    let (cmd, path) = match (args.get(1), args.get(2)) {
        (Some(c), Some(p)) => (c.as_str(), p),
        _ => {
            eprintln!("usage: pwb tree <page.html>\n       pwb stats <page.html> [extra.css ...]\n       pwb style <page.html> <tag> [extra.css ...]\n       pwb snap <address> <out.bmp>   (Windows)\n       pwb drive <command>            (Windows; `pwb drive help`)");
            std::process::exit(2);
        }
    };
    let page = std::fs::read_to_string(path).unwrap_or_else(|e| {
        eprintln!("cannot read {path}: {e}");
        std::process::exit(1)
    });
    let dom = html::parse(&page);
    let vp = Viewport { width: 1280.0, height: 800.0 };
    let extra = |from: usize| args[from.min(args.len())..].iter().filter_map(|p| std::fs::read_to_string(p).ok()).collect::<Vec<_>>().join("\n");
    match cmd {
        "tree" => {
            let mut s = String::new();
            dom.outline(Dom::ROOT, 0, &mut s);
            print!("{s}");
        }
        "stats" => {
            let css = format!("{}\n{}", extra(3), style::inline_sheets(&dom));
            let styles = style::compute(&dom, &css, vp);
            let (mut el, mut text, mut tags, mut display) = (0, 0, BTreeMap::new(), BTreeMap::new());
            for (id, n) in dom.nodes.iter().enumerate() {
                match &n.data {
                    NodeData::Element { tag, .. } => {
                        el += 1;
                        *tags.entry(tag.clone()).or_insert(0) += 1;
                        *display.entry(styles.display(id).to_string()).or_insert(0) += 1;
                    }
                    NodeData::Text(t) if !t.trim().is_empty() => text += 1,
                    _ => {}
                }
            }
            let rules = pwb::css::parse(&css, vp).rules.len();
            let mut top: Vec<_> = tags.into_iter().collect();
            top.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
            println!("elements {el}, text nodes {text}, author rules {rules}");
            println!("display: {display:?}");
            println!("top tags: {:?}", &top[..top.len().min(12)]);
        }
        "style" => {
            let tag = args.get(3).map(String::as_str).unwrap_or("body");
            let css = format!("{}\n{}", extra(4), style::inline_sheets(&dom));
            let styles = style::compute(&dom, &css, vp);
            for id in dom.find_tag(tag).into_iter().take(3) {
                let sorted: BTreeMap<_, _> = styles.by_node[id].iter().filter(|(k, _)| !k.starts_with("--")).collect();
                println!("<{tag}> #{id}: {sorted:?}");
            }
        }
        _ => eprintln!("unknown command {cmd}"),
    }
}
