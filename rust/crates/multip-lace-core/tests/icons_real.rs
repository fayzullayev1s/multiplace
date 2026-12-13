//! Icons of the apps actually installed on this machine. `cargo test --test icons_real -- --ignored --nocapture`
//! Reads /Applications only; writes the icon cache under a temp MULTIP_LACE_HOME.
use multip_lace_core::{adapter, icons};
use std::time::Instant;

#[test]
#[ignore]
fn every_offered_app_has_an_icon() {
    let home = std::env::temp_dir().join(format!("ma-icons-real-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::env::set_var("MULTIP_LACE_HOME", &home);
    let mut apps = Vec::new();
    for dir in ["/Applications", "/Applications/Utilities"] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for p in rd.flatten().map(|e| e.path()) {
                if p.extension().and_then(|s| s.to_str()) == Some("app") && (std::env::var("MA_ALL").is_ok() || adapter::offered(&p).is_some()) {
                    apps.push(p);
                }
            }
        }
    }
    apps.sort();
    let (mut missing, mut cold_total, mut warm_total) = (Vec::new(), 0u128, 0u128);
    for p in &apps {
        let s = p.to_str().unwrap();
        let t = Instant::now();
        let a = icons::app_icon(s);
        let cold = t.elapsed().as_millis();
        let t = Instant::now();
        let b = icons::app_icon(s);
        let warm = t.elapsed().as_millis();
        cold_total += cold;
        warm_total += warm;
        println!("{:<28} {:>5} ms cold {:>3} ms warm  {}", p.file_stem().unwrap().to_string_lossy(), cold, warm,
            a.as_ref().map(|u| format!("{} bytes", u.len())).unwrap_or("NONE".into()));
        assert_eq!(a, b);
        if a.is_none() { missing.push(s.to_string()); }
        if let Some(u) = a { assert!(u.starts_with("data:image/png;base64,")); }
    }
    println!("{} apps, cold total {cold_total} ms, warm total {warm_total} ms, missing {missing:?}", apps.len());
    let _ = std::fs::remove_dir_all(&home);
    assert!(missing.is_empty());
}
