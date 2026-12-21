//! Several profiles in one request, for the New Profile dialog.
//!
//! Every name is handled on its own: one failure neither stops the others nor undoes them. Whole
//! batch problems (too many names) and per-name problems (a duplicate) are both reported as
//! `BatchItem`s, so the UI has exactly one shape to render.
use crate::profile;
use serde::Serialize;

/// Most names accepted in one call.
pub const MAX_BATCH: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BatchItem {
    pub name: String,
    pub ok: bool,
    pub error: Option<String>,
}

impl BatchItem {
    fn done(name: &str) -> Self {
        BatchItem { name: name.to_string(), ok: true, error: None }
    }
    fn failed(name: &str, why: impl ToString) -> Self {
        BatchItem { name: name.to_string(), ok: false, error: Some(why.to_string()) }
    }
}

/// Pre-flight verdicts, one per name: `Some(reason)` means "do not run this one".
/// Duplicates are compared case-insensitively (macOS and Windows file systems are), and the FIRST
/// spelling wins: only later repeats are refused.
fn precheck(names: &[String]) -> Vec<Option<String>> {
    if names.len() > MAX_BATCH {
        let why = format!("too many names at once ({} given, at most {MAX_BATCH})", names.len());
        return names.iter().map(|_| Some(why.clone())).collect();
    }
    let mut seen: Vec<String> = Vec::new();
    names
        .iter()
        .map(|n| {
            let k = n.to_lowercase();
            if seen.contains(&k) {
                Some(format!("'{n}' appears more than once in this request"))
            } else {
                seen.push(k);
                None
            }
        })
        .collect()
}

fn run(names: &[String], mut op: impl FnMut(&str) -> Result<(), crate::Error>) -> Vec<BatchItem> {
    precheck(names)
        .into_iter()
        .zip(names)
        .map(|(verdict, name)| match verdict {
            Some(why) => BatchItem::failed(name, why),
            None => match op(name) {
                Ok(()) => BatchItem::done(name),
                Err(e) => BatchItem::failed(name, e),
            },
        })
        .collect()
}

/// Create an empty profile for each name.
pub fn create_many(app: &str, names: &[String]) -> Vec<BatchItem> {
    run(names, |n| profile::create(app, n).map(|_| ()))
}

/// Clone `from` once per name. The source is only read, so a failed copy leaves it untouched.
pub fn clone_many(app: &str, from: &str, names: &[String]) -> Vec<BatchItem> {
    run(names, |n| profile::clone_profile(app, from, n).map(|_| ()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths;

    const APP: &str = "Zqxbatchapp";

    fn with_root<T>(f: impl FnOnce() -> T) -> T {
        let _g = paths::env_guard();
        let dir = std::env::temp_dir().join(format!("ma-batch-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("MULTIPROAPP_HOME", &dir);
        let out = f();
        let _ = std::fs::remove_dir_all(&dir);
        out
    }

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn one_bad_name_does_not_stop_or_undo_the_others() {
        with_root(|| {
            let r = create_many(APP, &v(&["alpha", "../evil", "beta", "-bad"]));
            assert_eq!(r.iter().map(|i| i.ok).collect::<Vec<_>>(), [true, false, true, false]);
            assert!(r[1].error.as_deref().unwrap().contains("invalid profile name"));
            assert!(paths::profile_data_dir(APP, "alpha").unwrap().is_dir());
            assert!(paths::profile_data_dir(APP, "beta").unwrap().is_dir());
            assert_eq!(r[0].name, "alpha");
            assert_eq!(r[0].error, None);
        })
    }

    #[test]
    fn an_existing_profile_fails_alone() {
        with_root(|| {
            profile::create(APP, "taken").unwrap();
            let r = create_many(APP, &v(&["fresh", "taken", "fresh2"]));
            assert_eq!(r.iter().map(|i| i.ok).collect::<Vec<_>>(), [true, false, true]);
            assert!(r[1].error.as_deref().unwrap().contains("already exists"));
        })
    }

    #[test]
    fn duplicates_are_refused_case_insensitively_and_the_first_wins() {
        with_root(|| {
            let r = create_many(APP, &v(&["Work", "personal", "WORK", "work"]));
            assert_eq!(r.iter().map(|i| i.ok).collect::<Vec<_>>(), [true, true, false, false]);
            assert!(r[2].error.as_deref().unwrap().contains("more than once"));
            assert_eq!(profile::list().unwrap().iter().filter(|p| p.app == APP).count(), 2);
        })
    }

    #[test]
    fn more_than_twenty_names_creates_nothing() {
        with_root(|| {
            let names: Vec<String> = (0..21).map(|i| format!("p{i}")).collect();
            let r = create_many(APP, &names);
            assert_eq!(r.len(), 21);
            assert!(r.iter().all(|i| !i.ok && i.error.as_deref().unwrap().contains("too many")));
            assert!(profile::list().unwrap().iter().all(|p| p.app != APP));
            // exactly twenty is fine
            let ok: Vec<String> = (0..20).map(|i| format!("q{i}")).collect();
            assert!(create_many(APP, &ok).iter().all(|i| i.ok));
        })
    }

    #[test]
    fn an_empty_request_is_an_empty_answer() {
        with_root(|| assert!(create_many(APP, &[]).is_empty()))
    }

    #[test]
    fn clone_many_copies_the_source_and_reports_each_name() {
        with_root(|| {
            profile::create(APP, "src").unwrap();
            std::fs::write(paths::profile_data_dir(APP, "src").unwrap().join("Cookies"), "login").unwrap();
            profile::create(APP, "there").unwrap();
            let r = clone_many(APP, "src", &v(&["c1", "there", "c2", "bad/name", "C1"]));
            assert_eq!(r.iter().map(|i| i.ok).collect::<Vec<_>>(), [true, false, true, false, false]);
            for n in ["c1", "c2"] {
                let f = paths::profile_data_dir(APP, n).unwrap().join("Cookies");
                assert_eq!(std::fs::read_to_string(f).unwrap(), "login");
            }
            assert!(paths::profile_data_dir(APP, "src").unwrap().join("Cookies").exists());
        })
    }

    #[test]
    fn cloning_from_a_missing_source_fails_every_name() {
        with_root(|| {
            let r = clone_many(APP, "ghost", &v(&["a", "b"]));
            assert!(r.iter().all(|i| !i.ok));
            assert!(profile::list().unwrap().iter().all(|p| p.app != APP));
        })
    }

    #[test]
    fn the_json_shape_is_name_ok_error() {
        let j = serde_json::to_value(vec![BatchItem::done("a"), BatchItem::failed("b", "nope")]).unwrap();
        assert_eq!(
            j,
            serde_json::json!([{"name":"a","ok":true,"error":null},{"name":"b","ok":false,"error":"nope"}])
        );
    }
}
