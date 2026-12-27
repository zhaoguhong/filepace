# Native desktop releases

The desktop workflow tests the Rust workspace and the standalone [settings exporter](../migration/README.md) on macOS and Windows. A full build produces Universal, Apple Silicon and Intel Mac disk images and a Windows x64 current-user installer. Stable builds also include a signed-app ZIP per Mac architecture for native updates. Keep the exporter outside native application bundles and installers.

## Desktop checks

| Trigger | Mac test host | Windows test host | After tests |
| --- | --- | --- | --- |
| Branch push | Intel | Windows x64 | Build release binaries and installers only for packaging changes |
| Pull request | Apple Silicon | Windows x64 | Always compile release binaries. Build installers only for packaging changes |
| Manual checks | Apple Silicon by default, Intel on request | Windows x64 | No release build |
| Manual run with **Upload native installers and matching source** | Apple Silicon by default, Intel on request | Windows x64 | Build, verify and upload all installers and source |

Pushes use the Intel pool to avoid delays when Apple Silicon runners are scarce. The Rust tests run on the host architecture. Either Mac host can build and verify all three disk images.

The workflow checks the whole push or the pull request's merged changes against its base. Changes to `packaging/`, `icons/`, `examples/icons.rs`, `LICENSE`, `NOTICE`, the desktop workflow, `.gitattributes`, `.cargo/`, the Rust toolchain or the workspace and engine manifests trigger full packaging. Changes to `Cargo.lock` also qualify. Version-only edits in the root `Cargo.toml` and `Cargo.lock` are exempt so a routine version bump can use the manual release build. New branches use the merge base with the default branch. If Git cannot compare revisions, the workflow builds the installers.

Pushes that change only the top-level guides, `docs/` or `migration/README.md` skip desktop builds. Pull requests and manual runs still check these commits. A newer automatic run supersedes an older one for the same branch or pull request. Manual builds and explicit reruns run independently.

If GitHub reports that no runner acquired a job, check the job annotations before retrying. For a failed DMG build, look for the command, line number and exit status in the packaging step. The log shows the size of the staged files, the image capacity and free space on the host. Each image reserves 64 MiB above the payload for filesystem overhead. Empty space compresses when creating the download. Creation and detachment retry an explicit `Resource busy` error after one and two seconds. Verification uses the same delays only for the exact `hdiutil: verify failed - Resource temporarily unavailable` response, with or without the accompanying temporary recognition error for the same image. Checksum, signature and file comparison failures stop the build immediately.

## Build

Run the workspace checks from the repository root on both platforms.

```sh
cargo test --workspace --locked
cargo build --locked --release --bin filepace
```

Use the Rust toolchain pinned by `rust-toolchain.toml`. Build the app on the target OS so the platform shader compiler and resource tools run.

| System | Packaging command | Output under `target/release/bundle/` |
| --- | --- | --- |
| macOS with Xcode and Metal tools | `bash packaging/macos.sh` | `Filepace.app` and `Filepace_<version>_aarch64.dmg` on Apple Silicon |
| Windows with MSVC, Windows SDK and NSIS 3 | `.\packaging\windows.ps1` | `Filepace_<version>_x64-setup.exe` |

For a sidebar release, enable **Verify Windows sidebar discovery, Home, This PC and tree gestures with temporary profiles** on the manual workflow. The Windows job checks Shell discovery, runs the sidebar and PDF preview scenarios with isolated data and requires a clean exit after each window closes. For changes to the Google integration, enable **Check the official Google CLI installer and ACP help in a temporary profile**. This downloads the current Google package on both runners and verifies its digest and developer signature without signing into an account.

If GitHub cannot assign an Apple Silicon runner, select **Run Mac checks and packaging on an Intel Mac when ARM runners are busy** for a manual desktop run. The Intel runner runs the native tests, cross-compiles the Apple Silicon executable, builds the Intel executable and packages all three DMGs. The same archive, Windows checks and signing requirements apply. Verify the resulting Apple Silicon and Universal downloads on Apple Silicon before publishing.

### Intel Mac build

On a Mac with Xcode and Metal tools, build the x86_64 executable in its own target directory. The deployment target matches GPUI’s Metal shaders. Keep the Apple Silicon app and its legacy updater archive in the original bundle directory.

```sh
rustup target add x86_64-apple-darwin
MACOSX_DEPLOYMENT_TARGET=12.0 cargo build --release --locked --bin filepace --target x86_64-apple-darwin
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/x86_64-apple-darwin" bash packaging/macos.sh
```

The Intel disk image is `target/x86_64-apple-darwin/release/bundle/Filepace_<version>_x64.dmg`. The workflow collects the Intel DMG and, for stable releases, the matching `Filepace_*_x64.app.zip` in the shared macOS artifact. Include both when collecting stable builds by hand. The legacy Tauri feed still offers Apple Silicon and Windows only.

### Universal Mac build

On an Apple Silicon Mac, build both architectures as above, then combine the executables before signing the app. Keep the combined app in its own directory so the single-architecture apps remain intact.

```sh
target="${CARGO_TARGET_DIR:-target}"
universal="$target/universal"
mkdir -p "$universal/release"
lipo -create "$target/release/filepace" "$target/x86_64-apple-darwin/release/filepace" \
  -output "$universal/release/filepace"
CARGO_TARGET_DIR="$universal" bash packaging/macos.sh
lipo "$universal/release/bundle/Filepace.app/Contents/MacOS/filepace" -verify_arch arm64 x86_64
```

The workflow collects all three disk images in the Mac artifact. Keep the corresponding Universal ZIP with the other two native ZIPs. Native clients preserve the installed architecture, including Universal. Older versions select the smaller DMG for the running architecture.

### Package verification

The Mac script stages the app and resources, applies an ad-hoc signature and verifies the compressed disk image. It mounts the image read-only, checks the app signature and Applications link, compares the executable and license files, then detaches the volume. The Windows script checks the executable's x64 architecture and embedded version against the package manifest before compiling the installer. Both scripts print the installer's SHA-256 digest and leave installed apps untouched.

## Check the release candidate

1. Dispatch **Desktop checks and installers** with **Upload native installers and matching source** enabled. Confirm the run's commit matches the candidate. The macOS job runs native tests and builds from a clean extraction of that commit. The Windows job installs and exercises the release build as a standard user. Download both installer artifacts and **Filepace-source**. Check the SHA-256 digests of the files inside the artifact wrappers against the job logs.
2. Check all three Mac DMGs. Test Universal on both architectures. Confirm the expected executable architecture with `lipo -archs`. On Intel, check rendering on a Metal-capable GPU and record the macOS version. Mount each DMG read-only. Copy the app to a temporary folder, check `codesign --verify --strict` and launch the copied executable with `FILEPACE_DATA_DIR` set to an empty temporary directory. On Windows follow [the installation matrix](windows-installation.md).
3. Open temporary directories in two panes. Check independent tabs and selections, changes on disk, cancellation, name conflicts and restart. Verify that unfinished file operations block exit. For each copy or move compare destination bytes to a saved reference. A copy must leave the source intact, and a completed move must remove it only after the destination commits.
4. Verify every advertised integration on each platform. Check Finder or Explorer drag-in and drag-out separately from transfers between Filepace panes and windows. Test pressing and releasing Option on macOS or Ctrl on Windows during the gesture. Record unsupported cases in the release notes and the scenarios actually exercised in [the platform notes](scope.md).
5. Check that a temporary native profile restores its single-pane and split windows, theme, dark appearance and interrupted-operation records after a restart. Confirm that startup ignores any unrelated export files.

## Publish a preview or a stable release

Use the checked commit for the release tag. Include versions and target architectures, SHA-256 checksums, the Filepace license, notices for bundled dependencies, installation instructions and known limitations. The macOS preview uses ad-hoc signing without Apple notarization. The Windows installer has no publisher signature. Explain the Gatekeeper and SmartScreen implications when sharing a build.

Use English download labels in GitHub Assets and the release notes. List **macOS Universal (Apple Silicon + Intel)** first in the notes, followed by **macOS Apple Silicon**, **macOS Intel** and **Windows x64**. Set the asset label separately from the filename, for example `gh release upload "$tag" "$universal#Filepace $version — macOS Universal (Apple Silicon + Intel) · DMG"`.

Attach `Filepace-<commit>-source.tar.gz` from **Filepace-source** alongside the installers. This archive contains the tracked tree, including both Cargo lockfiles, the build and installation scripts and the standalone exporter source. Check it against the tagged tree before publishing. The read-only workflow uploads temporary Actions artifacts and never creates a GitHub release.

For the GPL-3.0-only native builds, check that the application contains both `LICENSE.txt` and `NOTICE.txt` from the exact release commit. Keep the original MIT notice for earlier code. Review third-party notices and licenses separately. When publishing installers for download, provide equivalent access to the complete Corresponding Source alongside them, including the scripts needed to build and install that exact version. Verify the source archive by rebuilding from a clean extraction. See [GPLv3, section 6](https://www.gnu.org/licenses/gpl-3.0.html#section6).

Publish previews as GitHub pre-releases and leave the current stable release marked as latest. Install previews manually. The desktop workflow builds and tests packages. Only request signing for a stable release on main. Publishing remains a separate step.

For a stable release, set `version` in the root `[workspace.package]` table to `X.Y.Z` and refresh both local package entries in `Cargo.lock` before building. Use the matching tag `vX.Y.Z` and upload the final installers under their original filenames. The [native updater](../native/updates.rs) checks the latest regular GitHub release. It accepts versions from `0.15.0` onward that are newer than the running build. For example, `0.20.0-rc.1` can update to `0.20.0`. Drafts, pre-releases and tags with build metadata are ignored.

For stable builds, also enable **Sign stable updates from main**. After both platform jobs pass, the workflow signs the installers using the existing repository update key on a separate runner. Download **Filepace-updates**. Publish the three `Filepace_<version>_<arch>.app.zip` archives, all seven native signatures, `native-latest.json`, `native-latest.json.sig`, `latest.json`, `Filepace.app.tar.gz` and its signature alongside the installers and source. The Windows installer has a second, Tauri-compatible signature embedded in the manifest. Verify both formats against the pinned public key. Never substitute the Tauri signature for the native installer signature.

Supply a short plain-text summary in the manual workflow or commit it to `docs/updates/<version>.txt` before building. The workflow input takes precedence. The signing job includes up to 4,096 characters of notes in `native-latest.json` and rejects longer input. Check the signed manifest lists all four installers and three ZIPs with their signatures. Keep the ZIP names and the app layout in sync with the native extractor and its tests.

The new native updater first downloads the signed manifest and its signature from `releases/latest/download/`. Verify both files through this route after publishing. If the manifest is unavailable or fails verification, the app checks the GitHub API. Versions 0.20.0 and 0.20.1 use only the API. Users who hit the API limit on these versions can install the newer release manually.

0.14.0 reads the legacy manifest. RC.1 and RC.2 skip releases with this manifest and require a manual install. Starting at 0.20.0 the native updater accepts mixed releases only with a matching native signature asset. The old feed remains necessary while supporting upgrades from Tauri.

## Sign and verify the installers

Complete any platform signing and notarization before signing updates. Filepace uses a separate Minisign signature for each final installer. This signature authenticates the download inside Filepace. Gatekeeper and SmartScreen still apply their own checks.

For offline native signing, on the signing machine, install Minisign and set `FILEPACE_MINISIGN_KEY` to the path of the existing Filepace update secret key in Minisign format. Keep the key outside the checkout. Place all four final installers and the three native Mac archives in the same bundle directory. Run the following from the repository root, replacing the example version with the release version.

```sh
version=0.20.0
bundle=target/release/bundle
mac="$bundle/Filepace_${version}_aarch64.dmg"
intel="$bundle/Filepace_${version}_x64.dmg"
universal="$bundle/Filepace_${version}_universal.dmg"
win="$bundle/Filepace_${version}_x64-setup.exe"
bash packaging/sign-update.sh "$FILEPACE_MINISIGN_KEY" "$mac"
bash packaging/sign-update.sh "$FILEPACE_MINISIGN_KEY" "$intel"
bash packaging/sign-update.sh "$FILEPACE_MINISIGN_KEY" "$universal"
bash packaging/sign-update.sh "$FILEPACE_MINISIGN_KEY" "$win"
for arch in aarch64 x64 universal; do
    update="$bundle/Filepace_${version}_${arch}.app.zip"
    bash packaging/sign-update.sh "$FILEPACE_MINISIGN_KEY" "$update"
    shasum -a 256 "$update"
done
shasum -a 256 "$mac" "$intel" "$universal" "$win"
```

The [signing script](../packaging/sign-update.sh) binds the native channel, version and exact installer filename to the signature. It verifies the result against the [public key](../packaging/update.pub) embedded in Filepace and refuses to replace an existing signature.

Upload each installer and update archive with its adjacent `.sig` file to the same release. Publish the final SHA-256 digests in the release notes. Filepace accepts installers up to 512 MiB and signatures up to 8 KiB. Check the uploaded filenames and digests against the signed originals before marking the release as latest.

## Download and install an update

By default, Filepace checks on startup and every six hours. Failed background requests retry after 5, 15 and 60 minutes before returning to the six-hour interval. The download setting controls whether to fetch a signed stable installer automatically. Disabling automatic checks disables automatic downloads too. Runs with `FILEPACE_DATA_DIR` or `ui-smoke` skip all automatic network activity for updates. Manual checks remain available.

Filepace verifies the downloaded bytes, version and platform before offering **Install and restart**. All windows share one download. A retry restarts the transfer after one or three seconds. On the next check the updater reuses completed packages only after fetching their signature and verifying them again. **Remind me later** postpones the banner for an hour. Finish file tasks before updating and confirm any running terminal sessions can close.

With the new updater, macOS replaces the installed bundle using the signed ZIP and Windows runs the current-user installer in passive mode. Filepace saves the workspace before quitting. The new app confirms startup after restoring the windows. A launch failure or an exit before confirmation triggers an attempt to restore and reopen the previous build. Clients through 0.27.1 still use their original installer flow for the first upgrade.

For a preview or a release without a matching signature, download the installer for your platform from [Filepace releases](https://github.com/zhaoguhong/filepace/releases). Compare its SHA-256 digest with the published value. On macOS run `shasum -a 256 <installer>`. On Windows run `Get-FileHash -Algorithm SHA256 -LiteralPath <installer>` in PowerShell. Replace `<installer>` with the quoted download path. If a digest or signature fails verification, discard the download and report the mismatch.

On macOS quit Filepace, open the DMG and drag Filepace into Applications. On Windows the stable [current-user installer](windows-installation.md) asks the running app to quit. Follow any prompts in Filepace. After installation, confirm the version in Settings.
