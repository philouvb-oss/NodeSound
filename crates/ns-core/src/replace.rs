//! Writing files so that a failure leaves the old one as it was.

use std::{
    ffi::OsString,
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io,
    path::{Path, PathBuf},
};

/// Links followed before giving up, as Linux does.
const LINKS: usize = 40;
/// Files left by programs that were stopped, before giving up.
const NAMES: u32 = 1000;

/// Has `write` fill a new file next to `path`, which then takes its place. The
/// file is given with its path, for what can only open one.
///
/// If `path` is a link, the file it leads to is replaced. The new file gets the
/// permissions of the old one. After a failure, nothing changed.
pub fn replace<T, E: From<io::Error>>(
    path: &Path,
    write: impl FnOnce(&Path, &mut File) -> Result<T, E>,
) -> Result<T, E> {
    let target = follow(path)?;
    let old = match fs::metadata(&target) {
        Ok(old) if old.is_dir() => return Err(io::Error::from(io::ErrorKind::IsADirectory).into()),
        Ok(old) if !old.is_file() => {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not an ordinary file").into());
        }
        Ok(old) => Some(old),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let (partial, mut file) = create(&target, old.is_some())?;
    let result = write(&partial, &mut file).and_then(|value| {
        if let Some(old) = &old {
            resemble(&partial, old);
        }
        fs::rename(&partial, &target)?;
        Ok(value)
    });
    if result.is_err() {
        // On a full disk, it would only take room.
        let _ = fs::remove_file(&partial);
    }
    result
}

/// The file that `path` leads to, which may not exist yet.
fn follow(path: &Path) -> io::Result<PathBuf> {
    let mut path = path.to_owned();
    for _ in 0..LINKS {
        let Ok(next) = fs::read_link(&path) else {
            return Ok(path);
        };
        // From the folder of the link, unless it is a whole path.
        path.pop();
        path.push(next);
    }
    Err(io::Error::other("too many symbolic links"))
}

/// Creates a file next to `target`, under a name that nothing has. If it is
/// `private`, only its owner can read it.
fn create(target: &Path, private: bool) -> io::Result<(PathBuf, File)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    for number in 1..=NAMES {
        let mut name = OsString::from(target);
        name.push(".nodesound-part");
        if number > 1 {
            name.push(number.to_string());
        }
        match options.open(&name) {
            Ok(file) => return Ok((name.into(), file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Gives a file the group and the permissions of the `old` one, as far as the
/// system and the disk allow it.
fn resemble(file: &Path, old: &Metadata) {
    #[cfg(unix)]
    let permissions = {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
        let same = |file: Metadata| file.gid() == old.gid();
        let group =
            fs::metadata(file).is_ok_and(same) || chown(file, None, Some(old.gid())).is_ok();
        // Another group is not to get what was allowed to the old one.
        let kept = if group { 0o777 } else { 0o707 };
        Permissions::from_mode(old.permissions().mode() & kept)
    };
    #[cfg(not(unix))]
    let permissions: Permissions = old.permissions();
    let _ = fs::set_permissions(file, permissions);
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        io::Write,
        os::unix::fs::{PermissionsExt, symlink},
    };

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("nodesound-replace-{}-{name}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn count(&self) -> usize {
            fs::read_dir(&self.0).unwrap().count()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn put(path: &Path, text: &str) -> io::Result<()> {
        replace(path, |_, file| file.write_all(text.as_bytes()))
    }

    fn is_link(path: &Path) -> bool {
        fs::symlink_metadata(path).unwrap().is_symlink()
    }

    #[test]
    fn links_stay_and_lead_to_the_new_content() {
        let folder = Folder::new("links");
        let at = |name: &str| folder.0.join(name);
        fs::create_dir(at("sub")).unwrap();
        symlink(at("sub/real"), at("whole")).unwrap();
        symlink("sub/real", at("relative")).unwrap();
        symlink("../relative", at("sub/chain")).unwrap();
        // The first one leads to nothing yet.
        for link in ["whole", "relative", "sub/chain"] {
            put(&at(link), link).unwrap();
            assert!(is_link(&at(link)), "{link}");
            assert_eq!(fs::read_to_string(at("sub/real")).unwrap(), link);
        }
        assert!(!is_link(&at("sub/real")));
        assert_eq!(folder.count(), 3);
        assert_eq!(fs::read_dir(at("sub")).unwrap().count(), 2);
    }

    #[test]
    fn links_in_a_circle_and_folders_are_refused() {
        let folder = Folder::new("circle");
        let (a, b) = (folder.0.join("a"), folder.0.join("b"));
        symlink(&a, &b).unwrap();
        symlink(&b, &a).unwrap();
        assert!(put(&a, "new").is_err());
        assert!(is_link(&a) && is_link(&b));
        assert!(put(&folder.0, "new").is_err());
        assert!(put(Path::new("/dev/null"), "new").is_err());
        assert_eq!(folder.count(), 2);
    }

    #[test]
    fn permissions_stay() {
        let folder = Folder::new("permissions");
        let path = folder.0.join("file");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        fs::write(&path, "old").unwrap();
        for wanted in [0o640, 0o600, 0o664, 0o444] {
            fs::set_permissions(&path, Permissions::from_mode(wanted)).unwrap();
            replace(&path, |partial, file| {
                assert_eq!(mode(partial), 0o600, "readable meanwhile");
                file.write_all(b"new")
            })
            .unwrap();
            assert_eq!(mode(&path), wanted);
        }
        // A new file is like any other.
        let other = folder.0.join("other");
        fs::write(&other, "").unwrap();
        let new = folder.0.join("new");
        put(&new, "new").unwrap();
        assert_eq!(mode(&new), mode(&other));
    }

    #[test]
    fn files_with_the_temporary_name_are_left_alone() {
        let folder = Folder::new("names");
        let path = folder.0.join("file");
        let taken = folder.0.join("file.nodesound-part");
        fs::write(&taken, "precious").unwrap();
        // Two at once: the last to end stays, whole.
        replace(&path, |first, file| {
            file.write_all(b"first")?;
            replace(&path, |second, file| {
                assert_ne!(first, second);
                file.write_all(b"second")
            })?;
            assert_eq!(fs::read(&path)?, b"second");
            io::Result::Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        assert_eq!(fs::read(&taken).unwrap(), b"precious");
        assert_eq!(folder.count(), 2);
    }

    #[test]
    fn a_failure_changes_nothing() {
        let folder = Folder::new("failure");
        let path = folder.0.join("file");
        for old in [None, Some("old")] {
            if let Some(old) = old {
                fs::write(&path, old).unwrap();
            }
            let result: io::Result<()> = replace(&path, |_, file| {
                file.write_all(b"half")?;
                Err(io::ErrorKind::StorageFull.into())
            });
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::StorageFull);
            assert_eq!(fs::read_to_string(&path).ok().as_deref(), old);
            assert_eq!(folder.count(), usize::from(old.is_some()));
        }
    }
}
