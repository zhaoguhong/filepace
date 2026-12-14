use super::*;
use serde_json::{Value, json};

const MAC: &str = "aarch64.dmg";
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
