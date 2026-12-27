//! Bounded package streaming. Each retry starts a clean file, since curl
//! cannot rewind a partially written stdout pipe.
use super::{curl, io_error};
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    process::Stdio,
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    thread,
    time::Duration,
};

#[derive(Default)]
pub struct DownloadProgress {
    pub downloaded: AtomicU64,
    pub retry: AtomicUsize,
}

const CANCELLED: &str = "已取消下载更新";

fn copy(
    source: impl Read,
    destination: &mut File,
    size: u64,
    progress: &DownloadProgress,
) -> io::Result<u64> {
    let mut source = source.take(size + 1);
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0;
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > size {
            return Err(io::Error::other("安装包超过清单标明的大小"));
        }
        destination.write_all(&buffer[..count])?;
        progress.downloaded.store(total, Ordering::Relaxed);
    }
    destination.sync_all()?;
    Ok(total)
}

pub(super) fn transfer(
    url: &str,
    size: u64,
    destination: &mut File,
    cancel: &AtomicBool,
    progress: &DownloadProgress,
) -> Result<(), String> {
    retry(destination, cancel, progress, |file| {
        let mut child = curl(url, size, "300")?
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(io_error)?;
        let source = child.stdout.take().expect("piped curl output");
        let (status, bytes) = thread::scope(|scope| {
            let reader = scope.spawn(move || copy(source, file, size, progress));
            while !reader.is_finished() {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    break;
                }
                thread::sleep(Duration::from_millis(60));
            }
            let status = child.wait().map_err(io_error)?;
            let bytes = reader
                .join()
                .map_err(|_| "读取安装包失败")?
                .map_err(io_error)?;
            Ok::<_, String>((status, bytes))
        })?;
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        match status.code() {
            Some(0) if bytes == size => Ok(true),
            // Short body, DNS, connection, partial transfer, timeout and
            // HTTP/2 stream failures. Do not retry TLS or local write errors.
            Some(0 | 5 | 6 | 7 | 16 | 18 | 28 | 52 | 55 | 56 | 92) => Ok(false),
            Some(35 | 60) => Err("无法建立安全连接，请检查系统时间和证书".into()),
            _ => Err("安装包下载失败，请检查网络后重试".into()),
        }
    })
}

fn retry(
    file: &mut File,
    cancel: &AtomicBool,
    progress: &DownloadProgress,
    mut attempt: impl FnMut(&mut File) -> Result<bool, String>,
) -> Result<(), String> {
    for (index, delay) in [0, 1, 3].into_iter().enumerate() {
        file.set_len(0).map_err(io_error)?;
        file.rewind().map_err(io_error)?;
        progress.downloaded.store(0, Ordering::Relaxed);
        progress.retry.store(index, Ordering::Relaxed);
        for _ in 0..delay * 20 {
            if cancel.load(Ordering::Relaxed) {
                return Err(CANCELLED.into());
            }
            thread::sleep(Duration::from_millis(50));
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        if attempt(file)? {
            return Ok(());
        }
    }
    Err("安装包下载中断，已重试两次，请稍后再试".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_resets_both_bytes_and_progress_and_rejects_oversize() {
        let mut file = tempfile::tempfile().unwrap();
        let progress = DownloadProgress::default();
        let data = b"complete download";
        retry(&mut file, &AtomicBool::new(false), &progress, |file| {
            let first = progress.retry.load(Ordering::Relaxed) == 0;
            assert_eq!(progress.downloaded.load(Ordering::Relaxed), 0);
            let payload = if first { &data[..5] } else { data };
            let count = copy(payload, file, data.len() as u64, &progress).unwrap();
            assert_eq!(count, payload.len() as u64);
            assert_eq!(progress.downloaded.load(Ordering::Relaxed), count);
            Ok(!first)
        })
        .unwrap();
        assert_eq!(progress.retry.load(Ordering::Relaxed), 1);
        file.rewind().unwrap();
        let mut result = Vec::new();
        file.read_to_end(&mut result).unwrap();
        assert_eq!(result, data);
        assert!(copy(&data[..], &mut file, 1, &progress).is_err());
    }

    #[test]
    fn cancellation_and_local_failures_stop_retries() {
        let mut file = tempfile::tempfile().unwrap();
        let progress = DownloadProgress::default();
        let cancel = AtomicBool::new(false);
        let mut count = 0;
        let error = retry(&mut file, &cancel, &progress, |_| {
            count += 1;
            cancel.store(true, Ordering::Relaxed);
            Ok(false)
        })
        .unwrap_err();
        assert_eq!(error, CANCELLED);
        assert_eq!(count, 1);
        let error = retry(&mut file, &AtomicBool::new(false), &progress, |_| {
            count += 1;
            Err("write".into())
        })
        .unwrap_err();
        assert_eq!(error, "write");
        assert_eq!(count, 2);
    }
}
