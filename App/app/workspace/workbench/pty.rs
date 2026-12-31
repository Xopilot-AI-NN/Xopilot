// Only mounted by an explicit local user action, never by an agent run.
use dioxus::prelude::*;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsRawFd, FromRawFd},
    path::Path,
};
use tokio::{io::unix::AsyncFd, process::Command};

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Input {
    Size { cols: u16, rows: u16 },
    Text { data: String },
    Ack(Ack),
}
#[derive(serde::Deserialize)]
enum Ack {
    #[serde(rename = "ack")]
    Written,
}

fn pair() -> io::Result<(File, File)> {
    let flags =
        libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: each successful call returns a fresh descriptor owned by File.
    unsafe {
        let fd =
            libc::posix_openpt(flags | libc::O_NONBLOCK);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let master = File::from_raw_fd(fd);
        if libc::grantpt(fd) != 0 || libc::unlockpt(fd) != 0
        {
            return Err(io::Error::last_os_error());
        }
        let peer =
            libc::ioctl(fd, libc::TIOCGPTPEER, flags);
        if peer < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((master, File::from_raw_fd(peer)))
    }
}

struct Bridge(document::Eval);
impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

async fn session(folder: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        folder.is_absolute() && folder.is_dir()
    );
    let (master, slave) = pair()?;
    // SAFETY: File owns a stable descriptor until AsyncFd deregisters it.
    let fd = unsafe { AsyncFd::register(master) }?;
    let shell = std::env::var_os("SHELL")
        .filter(|s| Path::new(s).is_absolute())
        .unwrap_or_else(|| "/bin/sh".into());
    let mut cmd = Command::new(shell);
    crate::services::execution::prepare_local_terminal(
        &mut cmd,
    );
    cmd.current_dir(folder)
        .arg("-i")
        .env("TERM", "xterm-256color")
        .stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave)
        .kill_on_drop(true);
    // SAFETY: only session/tty syscalls run in the forked child after stdio setup.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0
                || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut bridge = Bridge(document::eval(concat!(
        include_str!("../../../assets/xterm/xterm.js"),
        "\n",
        include_str!("../../../assets/xterm/addon-fit.js"),
        "\n",
        include_str!("pty.js")
    )));
    let mut child = None;
    let mut buf = [0; 8192];
    let mut ready = true;
    let mut pending = Vec::new();
    loop {
        tokio::select! {
            reply = bridge.0.recv::<Input>() => match reply? {
                Input::Size{cols,rows} => {
                    let size = libc::winsize { ws_row: rows.clamp(1,500), ws_col: cols.clamp(2,1000), ws_xpixel:0, ws_ypixel:0 };
                    // SAFETY: size is initialized and the master is still open.
                    if unsafe { libc::ioctl(fd.as_raw_fd(),libc::TIOCSWINSZ,&size) } < 0 {
                        return Err(io::Error::last_os_error().into());
                    }
                    if child.is_none() {
                        child = Some(cmd.spawn()?);
                        // Release all parent copies of the slave so EOF is observable.
                        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
                    }
                }
                Input::Text{data} => {
                    anyhow::ensure!(pending.len() + data.len() <= 1024*1024);
                    pending.extend_from_slice(data.as_bytes());
                }
                Input::Ack(_) => ready = true,
            },
            result = fd.async_io(tokio::io::Interest::WRITABLE, |mut f| f.write(&pending)), if !pending.is_empty() => {
                let n = result?;
                pending.drain(..n);
            }
            result = fd.async_io(tokio::io::Interest::READABLE, |mut f| f.read(&mut buf)), if ready && child.is_some() => {
                match result {
                    Ok(0) => break,
                    Err(e) if e.raw_os_error() == Some(libc::EIO) => break,
                    Ok(n) => { bridge.0.send(&buf[..n])?; ready = false; }
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }
    Ok(())
}

#[component]
pub(super) fn Console(
    folder: String,
    on_exit: EventHandler<bool>,
) -> Element {
    rsx! {
        style { {include_str!("../../../assets/xterm/xterm.css")} }
        div { class:"terminal-screen", onmounted: move |_| {
            let folder = folder.clone();
            spawn(async move { on_exit.call(session(Path::new(&folder)).await.is_err()); });
        } }
    }
}
