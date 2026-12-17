use super::*;
use serde_json::{Value, json};

const MAC: &str = "aarch64.dmg";
const INTEL_MAC: &str = "x64.dmg";
const WINDOWS: &str = "x64-setup.exe";
const TEST_KEY: &str = "RWRmaXh0dXJlMfmWzOqyZo+s6l/ac8745tUF6IZpDgG+Z4vvQT+VugpU";
const NAME: &str = "Filepace_0.16.0_aarch64.dmg";
const TEST_SIG: &str = "untrusted comment: test fixture only
RURmaXh0dXJlMfr/KSA+Y2Mg7n6dyoXgeyWj0eRVjYwrFNSPXRKyGbiSS8fO6uW3Z/cCUelNz12vP1cnW9R8toUfcaK+U1ITswU=
trusted comment: filepace-native version:0.16.0 file:Filepace_0.16.0_aarch64.dmg
K2HJfXg1MCIOh8qkVu61GZUCp3Kg5pqZ/xl2W+8wAdlRYlTHU6dojIqiWhDRBAFHWGjz9q9R9SPHsJiawE8dDw==";

fn asset(version: &str, name: &str) -> Value {
    json!({
        "name":name, "state":"uploaded", "size":123,
        "browser_download_url":format!("{RELEASES}/download/v{version}/{name}")
    })
}

fn release(version: &str, target: &str) -> Value {
    let name = format!("Filepace_{version}_{target}");
    json!({
        "tag_name":format!("v{version}"), "draft":false, "prerelease":false,
        "assets":[asset(version,&name),asset(version,&format!("{name}.sig"))]
    })
}

fn parse(data: &Value, platform: &str) -> Option<Release> {
    select(&serde_json::to_vec(data).unwrap(), "0.15.0-dev", platform).unwrap()
}

#[test]
fn requires_higher_stable_semver_and_project_native_channel() {
    for version in [
        "0.14.0",
        "0.14.999",
        "0.15.0-dev",
        "0.16.0-rc.1",
        "0.16.0+test",
        "1.0.0/other",
    ] {
        assert!(parse(&release(version, WINDOWS), WINDOWS).is_none());
    }
    let mut data = release("0.15.0", WINDOWS);
    assert_eq!(parse(&data, WINDOWS).unwrap().version, "0.15.0");
    assert!(
        select(&serde_json::to_vec(&data).unwrap(), "0.15.0", WINDOWS)
            .unwrap()
            .is_none()
    );
    for flag in ["draft", "prerelease"] {
        data[flag] = true.into();
        assert!(parse(&data, WINDOWS).is_none());
        data[flag] = false.into();
    }
    for name in ["latest.json", "Filepace.app.tar.gz"] {
        data["assets"]
            .as_array_mut()
            .unwrap()
            .push(asset("0.15.0", name));
    }
    assert!(parse(&data, WINDOWS).unwrap().can_install());
    data["assets"][1] = asset("0.15.0", "latest.json");
    assert!(parse(&data, WINDOWS).is_none());
    assert!(select(b"{}", "0.15.0", MAC).is_err());
}

#[test]
fn requires_exact_platform_name_size_and_repository_url() {
    let mut data = release("0.16.0", MAC);
    assert!(parse(&data, INTEL_MAC).is_none());
    assert!(parse(&release("0.16.0", INTEL_MAC), MAC).is_none());
    assert!(parse(&data, WINDOWS).is_none());
    let signed = parse(&data, MAC).unwrap();
    assert!(signed.can_install());
    assert_eq!(signed.size(), 123);
    data["assets"][1]["browser_download_url"] = "https://example.invalid/signature".into();
    let manual = parse(&data, MAC).unwrap();
    assert!(!manual.can_install());
    assert!(manual.download(&AtomicBool::new(false)).is_err());
    for size in [0, MAX_INSTALLER + 1] {
        data["assets"][0]["size"] = size.into();
        assert!(parse(&data, MAC).is_none());
    }
    data["assets"][0]["size"] = 123.into();
    data["assets"][0]["browser_download_url"] = "http://example.invalid/installer".into();
    assert!(parse(&data, MAC).is_none());
}

#[test]
fn verifies_signed_payload_and_rejects_corruption_and_wrong_key() {
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), b"fixture installer").unwrap();
    assert!(PublicKey::from_base64(PUBLIC_KEY).is_ok());
    for text in [TEST_SIG.to_string(), STANDARD.encode(TEST_SIG)] {
        let signature = decode_signature(text.as_bytes(), "0.16.0", NAME).unwrap();
        verify(&mut file.reopen().unwrap(), &signature, TEST_KEY).unwrap();
        assert!(verify(&mut file.reopen().unwrap(), &signature, PUBLIC_KEY).is_err());
        assert!(verify(&mut &b"corrupted installer"[..], &signature, TEST_KEY).is_err());
    }
}

#[test]
fn rejects_replays_and_unsigned_changes_to_channel_version_or_platform() {
    assert!(decode_signature(TEST_SIG.as_bytes(), "0.17.0", NAME).is_err());
    assert!(
        decode_signature(
            TEST_SIG.as_bytes(),
            "0.16.0",
            "Filepace_0.16.0_x64-setup.exe"
        )
        .is_err()
    );
    let legacy = TEST_SIG.replace("filepace-native ", "");
    assert!(decode_signature(legacy.as_bytes(), "0.16.0", NAME).is_err());
    let forged = TEST_SIG.replace("0.16.0", "0.17.0");
    let parsed =
        decode_signature(forged.as_bytes(), "0.17.0", "Filepace_0.17.0_aarch64.dmg").unwrap();
    assert!(verify(&mut &b"fixture installer"[..], &parsed, TEST_KEY).is_err());
}

// Packaging fixture signed with an ephemeral test key, not the release key.
const FEED_KEY: &str = "RWS5o/DxQw4QzpVsF53I7sPU5R4gyDr6in+aGLSegoLFuP68a96526FC";
const FEED: &[u8] = include_bytes!("fixtures/native-latest.json");
const FEED_SIG: &[u8] = include_bytes!("fixtures/native-latest.json.sig");

#[test]
fn direct_downloads_find_each_signed_installer_without_api_access() {
    for (target, size) in [(WINDOWS, 17), (MAC, 17), (INTEL_MAC, 13)] {
        for current in ["0.20.1", "0.20.2", "0.21.0"] {
            let selected = check_sources(
                current,
                target,
                FEED_KEY,
                &AtomicBool::new(false),
                |url, _| {
                    if url == format!("{RELEASES}/latest/download/native-latest.json") {
                        Ok(FEED.to_vec())
                    } else {
                        assert_eq!(
                            url,
                            format!("{RELEASES}/latest/download/native-latest.json.sig")
                        );
                        Ok(FEED_SIG.to_vec())
                    }
                },
            )
            .unwrap();
            if current == "0.20.1" {
                let release = selected.unwrap();
                assert_eq!(release.version, "0.20.2");
                assert!(release.can_install());
                assert_eq!(release.name, format!("Filepace_0.20.2_{target}"));
                assert_eq!(release.size(), size);
            } else {
                assert!(selected.is_none());
            }
        }
    }
}

#[test]
fn missing_or_tampered_manifest_uses_the_independent_api_result() {
    let mut changed = FEED.to_vec();
    changed.push(b' ');
    for data in [
        Err("HTTP 404".to_string()),
        Ok(changed),
        Ok(b"html".to_vec()),
    ] {
        let found = check_sources(
            "0.20.1",
            WINDOWS,
            FEED_KEY,
            &AtomicBool::new(false),
            |url, _| {
                if url == LATEST {
                    Ok(release("0.20.3", WINDOWS).to_string().into_bytes())
                } else if url.ends_with(".sig") {
                    Ok(FEED_SIG.to_vec())
                } else {
                    data.clone()
                }
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(found.version, "0.20.3");
    }
}

#[test]
fn reports_both_failures_and_never_retries_after_cancel() {
    let cancel = AtomicBool::new(false);
    let error = check_sources("0.20.1", WINDOWS, PUBLIC_KEY, &cancel, |url, _| {
        if url == LATEST {
            response(Some(22), b"403".to_vec())
        } else if url.ends_with(".sig") {
            Ok(FEED_SIG.to_vec())
        } else {
            Ok(FEED.to_vec())
        }
    })
    .unwrap_err();
    assert!(error.contains("HTTP 403") && error.contains("签名校验失败"));
    let mut calls = 0;
    let result = check_sources("0.20.1", WINDOWS, PUBLIC_KEY, &cancel, |_, _| {
        calls += 1;
        cancel.store(true, Ordering::Relaxed);
        Err("cancelled".into())
    });
    assert!(result.is_err());
    assert_eq!(calls, 1);
}

#[test]
fn strips_only_the_http_trailer_and_distinguishes_network_errors() {
    assert_eq!(
        response(Some(0), b"signature\n200".to_vec()).unwrap(),
        b"signature\n"
    );
    for (exit, status, reason) in [
        (22, "429", "HTTP 429"),
        (22, "404", "HTTP 404"),
        (28, "000", "超时"),
        (7, "000", "连接"),
        (6, "000", "解析"),
        (60, "000", "证书"),
    ] {
        assert!(
            response(Some(exit), status.as_bytes().to_vec())
                .unwrap_err()
                .contains(reason)
        );
    }
}
