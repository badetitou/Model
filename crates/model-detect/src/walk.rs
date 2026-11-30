//! Parallel directory walk shared by the crates that scan a source tree.

/// Visits the entries of `walker` on several threads (a large tree, as the
/// OpenJDK's 300,000 entries, is bound by directory reads) and returns what
/// `visit` keeps, in no particular order: callers sort.
///
/// An entry the walk cannot read stops it with that error when `strict`;
/// otherwise it is skipped.
pub fn par_walk<T: Send>(
    walker: &ignore::WalkBuilder,
    strict: bool,
    visit: impl Fn(&ignore::DirEntry) -> Option<T> + Sync,
) -> anyhow::Result<Vec<T>> {
    use std::sync::Mutex;
    let out: Mutex<Vec<T>> = Mutex::new(Vec::new());
    let error: Mutex<Option<ignore::Error>> = Mutex::new(None);
    walker.build_parallel().run(|| {
        let (out, error, visit) = (&out, &error, &visit);
        // Each thread collects locally and hands its share over at the end.
        let mut local = Local {
            kept: Vec::new(),
            out,
        };
        Box::new(move |entry| match entry {
            Ok(e) => {
                local.kept.extend(visit(&e));
                ignore::WalkState::Continue
            }
            Err(e) if strict => {
                if let Ok(mut slot) = error.lock() {
                    slot.get_or_insert(e);
                }
                ignore::WalkState::Quit
            }
            Err(_) => ignore::WalkState::Continue,
        })
    });
    if let Some(e) = error.into_inner().ok().flatten() {
        return Err(e.into());
    }
    out.into_inner()
        .map_err(|_| anyhow::anyhow!("a directory walk thread panicked"))
}

/// A thread's results, appended to the shared list when the thread is done
/// with its visitor.
struct Local<'a, T> {
    kept: Vec<T>,
    out: &'a std::sync::Mutex<Vec<T>>,
}

impl<T> Drop for Local<'_, T> {
    fn drop(&mut self) {
        if let Ok(mut out) = self.out.lock() {
            out.append(&mut self.kept);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_file() {
        let d = std::env::temp_dir().join(format!("model-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for i in 0..50 {
            let sub = d.join(format!("d{}", i % 7)).join(format!("e{}", i % 3));
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(sub.join(format!("f{i}.txt")), "x").unwrap();
        }
        let mut names = par_walk(&ignore::WalkBuilder::new(&d), true, |e| {
            e.file_type()
                .is_some_and(|t| t.is_file())
                .then(|| e.file_name().to_string_lossy().into_owned())
        })
        .unwrap();
        names.sort();
        let mut want: Vec<String> = (0..50).map(|i| format!("f{i}.txt")).collect();
        want.sort();
        assert_eq!(names, want);
        let missing = d.join("missing");
        assert!(par_walk(&ignore::WalkBuilder::new(&missing), true, |_| Some(())).is_err());
        assert!(
            par_walk(&ignore::WalkBuilder::new(&missing), false, |_| Some(()))
                .unwrap()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
