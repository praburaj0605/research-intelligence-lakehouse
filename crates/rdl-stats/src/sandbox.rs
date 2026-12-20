//! Landlock sandbox for the statistics engine child (KI-027, threat model T15).
//!
//! The engine needs no network and no files beyond the Python installation:
//! its input arrives on stdin and its result leaves on stdout. Before exec,
//! the child restricts itself to:
//! - read and execute under the system and Python directories, and read the
//!   one input file of the run; no mounted secrets (`/run/secrets`), no
//!   other files, no writes;
//! - no TCP bind or connect (Landlock ABI 4, Linux 6.7+);
//! - no signals or abstract UNIX sockets to processes outside the sandbox
//!   (ABI 6).
//!
//! A sandboxed process also cannot ptrace processes outside its domain, so
//! the worker's memory (and its database connection) stays out of reach.
//! The ruleset is built in the parent; after fork the child makes only two
//! raw system calls, which are async-signal-safe.
#![allow(unsafe_code)]

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

const SYS_CREATE_RULESET: libc::c_long = 444;
const SYS_ADD_RULE: libc::c_long = 445;
const SYS_RESTRICT_SELF: libc::c_long = 446;
const CREATE_RULESET_VERSION: u32 = 1;
const RULE_PATH_BENEATH: libc::c_int = 1;

const FS_EXECUTE: u64 = 1 << 0;
const FS_READ_FILE: u64 = 1 << 2;
const FS_READ_DIR: u64 = 1 << 3;
const FS_REFER: u64 = 1 << 13;
const FS_TRUNCATE: u64 = 1 << 14;
const FS_IOCTL_DEV: u64 = 1 << 15;
const NET_BIND_TCP: u64 = 1 << 0;
const NET_CONNECT_TCP: u64 = 1 << 1;
const SCOPE_ABSTRACT_UNIX: u64 = 1 << 0;
const SCOPE_SIGNAL: u64 = 1 << 1;

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

/// Directories the engine may read: the system, and the interpreter's prefix.
pub fn read_roots(python: &str) -> Vec<std::path::PathBuf> {
    let mut v: Vec<std::path::PathBuf> = [
        "/usr", "/lib", "/lib64", "/bin", "/etc", "/proc", "/sys", "/dev",
    ]
    .iter()
    .map(Into::into)
    .collect();
    // A venv or /usr/local: two levels above `<prefix>/bin/python`.
    if let Some(prefix) = Path::new(python).parent().and_then(Path::parent) {
        v.push(prefix.to_path_buf());
    }
    // A venv's interpreter is a link to the real installation, which holds the
    // standard library (CI's setup-python keeps it under /opt/hostedtoolcache).
    if let Some(prefix) = std::fs::canonicalize(python)
        .ok()
        .as_deref()
        .and_then(Path::parent)
        .and_then(Path::parent)
        && !v.iter().any(|r| r == prefix)
    {
        v.push(prefix.to_path_buf());
    }
    v
}

/// The kernel's Landlock ABI version, or None when unavailable.
pub fn abi() -> Option<i32> {
    // SAFETY: landlock_create_ruleset with a NULL attribute and the VERSION
    // flag only returns a number; it touches no memory.
    let r = unsafe {
        libc::syscall(
            SYS_CREATE_RULESET,
            std::ptr::null::<u8>(),
            0usize,
            CREATE_RULESET_VERSION,
        )
    };
    (r > 0).then_some(r as i32)
}

/// A built ruleset, applied to the child just before exec.
pub struct Sandbox {
    ruleset: OwnedFd,
    /// What is enforced, recorded with each run: `landlock-abi7: fs, tcp, scope`.
    pub description: String,
}

impl Sandbox {
    /// Build the ruleset for an engine run with `python`, reading `input`.
    pub fn build(python: &str, input: Option<&Path>) -> std::io::Result<Self> {
        let abi = abi()
            .ok_or_else(|| std::io::Error::other("Landlock is not available in this kernel"))?;
        let mut fs = (1u64 << 13) - 1; // every ABI 1 right
        if abi >= 2 {
            fs |= FS_REFER;
        }
        if abi >= 3 {
            fs |= FS_TRUNCATE;
        }
        if abi >= 5 {
            fs |= FS_IOCTL_DEV;
        }
        let net = if abi >= 4 {
            NET_BIND_TCP | NET_CONNECT_TCP
        } else {
            0
        };
        let scoped = if abi >= 6 {
            SCOPE_ABSTRACT_UNIX | SCOPE_SIGNAL
        } else {
            0
        };
        let attr = RulesetAttr {
            handled_access_fs: fs,
            handled_access_net: net,
            scoped,
        };
        // SAFETY: attr is a valid, initialised struct of the size passed.
        let fd = unsafe {
            libc::syscall(
                SYS_CREATE_RULESET,
                &attr as *const RulesetAttr,
                std::mem::size_of::<RulesetAttr>(),
                0u32,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the kernel returned a new file descriptor that we now own.
        let ruleset = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        let read = FS_EXECUTE | FS_READ_FILE | FS_READ_DIR;
        for root in read_roots(python) {
            let Ok(dir) = std::fs::File::open(&root) else {
                continue; // a path this system does not have
            };
            let rule = PathBeneathAttr {
                allowed_access: read,
                parent_fd: dir.as_raw_fd(),
            };
            // SAFETY: rule is a valid struct; both descriptors are open.
            let r = unsafe {
                libc::syscall(
                    SYS_ADD_RULE,
                    ruleset.as_raw_fd(),
                    RULE_PATH_BENEATH,
                    &rule as *const PathBeneathAttr,
                    0u32,
                )
            };
            if r < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        if let Some(input) = input {
            let file = std::fs::File::open(input)?;
            let rule = PathBeneathAttr {
                allowed_access: FS_READ_FILE,
                parent_fd: file.as_raw_fd(),
            };
            // SAFETY: rule is a valid struct; both descriptors are open.
            let r = unsafe {
                libc::syscall(
                    SYS_ADD_RULE,
                    ruleset.as_raw_fd(),
                    RULE_PATH_BENEATH,
                    &rule as *const PathBeneathAttr,
                    0u32,
                )
            };
            if r < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        let mut parts = vec!["fs"];
        if net != 0 {
            parts.push("tcp");
        }
        if scoped != 0 {
            parts.push("scope");
        }
        Ok(Self {
            ruleset,
            description: format!("landlock-abi{abi}: {}", parts.join(", ")),
        })
    }

    /// Restrict the calling process. Only call it in the child after fork:
    /// it makes two system calls and allocates nothing.
    pub fn restrict_child(fd: i32) -> std::io::Result<()> {
        // SAFETY: prctl and landlock_restrict_self take integers only.
        unsafe {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::syscall(SYS_RESTRICT_SELF, fd, 0u32) != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    pub fn fd(&self) -> i32 {
        self.ruleset.as_raw_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;

    /// The child can read its interpreter but not a secret elsewhere, cannot
    /// write, and cannot open a TCP connection to a listening local port.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn the_child_cannot_read_secrets_write_or_connect() {
        let Some(abi) = abi() else {
            eprintln!("Landlock unavailable; skipping");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("database-url");
        std::fs::write(&secret, "postgres://secret").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let script = format!(
            r#"
import socket
out = []
out.append("usr:" + str(len(open("/usr/lib/os-release").read()) > 0) if __import__("os").path.exists("/usr/lib/os-release") else "usr:True")
for name, f in [("secret", lambda: open({secret:?}).read()), ("write", lambda: open({dir:?} + "/x", "w").write("x"))]:
    try:
        f(); out.append(name + ":allowed")
    except PermissionError:
        out.append(name + ":denied")
try:
    socket.create_connection(("127.0.0.1", {port}), timeout=2); out.append("tcp:allowed")
except PermissionError:
    out.append("tcp:denied")
except OSError as e:
    out.append("tcp:error:" + str(e))
print(" ".join(out))
"#,
            secret = secret.to_string_lossy(),
            dir = dir.path().to_string_lossy(),
        );
        let sandbox = Sandbox::build("/usr/bin/python3", None).unwrap();
        let fd = sandbox.fd();
        let mut cmd = std::process::Command::new("/usr/bin/python3");
        cmd.args(["-I", "-c", &script]);
        // SAFETY: only async-signal-safe system calls between fork and exec.
        unsafe {
            cmd.pre_exec(move || Sandbox::restrict_child(fd));
        }
        let out = cmd.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(
            out.status.success(),
            "{text} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(text.contains("usr:True"), "{text}");
        assert!(text.contains("secret:denied"), "{text}");
        assert!(text.contains("write:denied"), "{text}");
        if abi >= 4 {
            assert!(text.contains("tcp:denied"), "{text}");
            assert!(sandbox.description.contains("tcp"));
        }
        // Without the sandbox the same script reads the secret: the test can see.
        let out = std::process::Command::new("/usr/bin/python3")
            .args(["-I", "-c", &script])
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("secret:allowed"));
        drop(listener);
    }
}

#[cfg(test)]
mod roots_tests {
    use super::read_roots;

    /// CI keeps the real Python outside /usr and links a venv to it; the engine must be able
    /// to read the real installation (its standard library), not just the venv.
    #[test]
    fn a_venv_link_adds_the_real_installation_to_the_read_roots() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().canonicalize().unwrap().join("hosted/3.13/x64");
        std::fs::create_dir_all(real.join("bin")).unwrap();
        std::fs::write(real.join("bin/python3"), b"").unwrap();
        let venv = dir.path().canonicalize().unwrap().join("venv");
        std::fs::create_dir_all(venv.join("bin")).unwrap();
        std::os::unix::fs::symlink(real.join("bin/python3"), venv.join("bin/python")).unwrap();
        let roots = read_roots(venv.join("bin/python").to_str().unwrap());
        assert!(roots.contains(&venv), "the venv itself: {roots:?}");
        assert!(roots.contains(&real), "the real installation: {roots:?}");
        // A plain interpreter adds one root, not a duplicate.
        let plain = read_roots(real.join("bin/python3").to_str().unwrap());
        assert_eq!(plain.iter().filter(|r| **r == real).count(), 1, "{plain:?}");
    }
}
