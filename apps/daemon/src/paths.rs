// SPDX-License-Identifier: MPL-2.0

use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use rustix::{fs::OFlags, process::getuid};
use tokio::net::UnixListener;

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

fn check_dir(path: &Path) -> io::Result<()> {
    let info = path.symlink_metadata()?;
    if !path.is_absolute()
        || !info.is_dir()
        || info.uid() != getuid().as_raw()
        || info.mode() & 0o7777 != 0o700
    {
        return Err(denied());
    }
    Ok(())
}

pub struct Instance {
    _lock: File,
    socket: PathBuf,
    socket_id: (u64, u64),
    pub listener: UnixListener,
    pub data: PathBuf,
}

impl Instance {
    pub fn start() -> io::Result<Self> {
        let runtime = env::var_os("XDG_RUNTIME_DIR").ok_or_else(denied)?;
        let base = env::var_os("XDG_DATA_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|s| PathBuf::from(s).join(".local/share")))
            .ok_or_else(denied)?;
        Self::bind(Path::new(&runtime), &base)
    }

    pub(crate) fn bind(runtime: &Path, base: &Path) -> io::Result<Self> {
        check_dir(runtime)?;
        if !base.is_absolute() {
            return Err(denied());
        }
        let run = runtime.join("tuxt");
        let data = base.join("tuxt");
        for dir in [&run, &data] {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            check_dir(dir)?;
        }
        // Lock the data directory's writer even across different runtime paths.
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
            .mode(0o600)
            .open(data.join("writer.lock"))?;
        let info = lock.metadata()?;
        if !info.is_file()
            || info.uid() != getuid().as_raw()
            || info.nlink() != 1
            || info.mode() & 0o7777 != 0o600
        {
            return Err(denied());
        }
        lock.try_lock()?;
        let socket = run.join("tuxt.sock");
        match socket.symlink_metadata() {
            Ok(info) if info.file_type().is_socket() && info.uid() == getuid().as_raw() => {
                match std::os::unix::net::UnixStream::connect(&socket) {
                    Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                        fs::remove_file(&socket)?
                    }
                    _ => return Err(io::ErrorKind::AddrInUse.into()),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return Err(denied()),
        }
        let listener = UnixListener::bind(&socket)?;
        fs::set_permissions(&socket, Permissions::from_mode(0o600))?;
        let bound = socket.symlink_metadata()?;
        Ok(Self {
            socket_id: (bound.dev(), bound.ino()),
            _lock: lock,
            socket,
            listener,
            data,
        })
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // A replacement at the same pathname belongs to someone else.
        if self.socket.symlink_metadata().is_ok_and(|info| {
            info.file_type().is_socket() && (info.dev(), info.ino()) == self.socket_id
        }) {
            let _ = fs::remove_file(&self.socket);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shutdown_preserves_replacement_socket() {
        let base = crate::tests::dir();
        let instance = Instance::bind(base.path(), base.path()).unwrap();
        let socket = instance.socket.clone();
        fs::rename(&socket, socket.with_extension("old")).unwrap();
        let _replacement = UnixListener::bind(&socket).unwrap();
        drop(instance);
        assert!(socket.symlink_metadata().unwrap().file_type().is_socket());
    }

    #[tokio::test]
    async fn requires_private_runtime_and_one_writer() {
        let base = crate::tests::dir();
        let path = base.path();
        let first = Instance::bind(path, path).unwrap();
        assert_eq!(first.socket.metadata().unwrap().mode() & 0o777, 0o600);
        assert!(Instance::bind(path, path).is_err());
        drop(first);
        let socket = path.join("tuxt/tuxt.sock");
        fs::write(&socket, []).unwrap();
        assert!(Instance::bind(path, path).is_err() && socket.is_file());
        fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
        assert!(Instance::bind(path, path).is_err());
    }
}
