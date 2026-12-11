# Download and install

Published builds are available from the [desktop releases page](https://github.com/MichaelAkridge-NOAA/jetstream-desktop/releases). New versions built on `main` and manually tagged builds first create a draft release, which is not available until a maintainer publishes it.
When available, development builds of the Windows portable version can also be downloaded from [GitHub Actions](https://github.com/MichaelAkridge-NOAA/jetstream-desktop/actions/workflows/desktop.yml) (open a successful run and scroll to **Artifacts**: `jetstream-desktop-windows-portable`). GitHub wraps each artifact in a ZIP, so unzip the artifact first to reach the portable ZIP. Actions doesn't build the installers or the macOS and Linux versions.

## Before you install: Google Cloud SDK

!!! warning "Required for every version (Windows, macOS, Linux; installer or portable)"
    JetStream signs in and reaches your buckets through the Google Cloud SDK (`gcloud`). Install it and sign in once before using JetStream:

    1. [Install the Google Cloud SDK](https://cloud.google.com/sdk/docs/install).
    2. In a new terminal (Command Prompt, PowerShell or Terminal), set it up and sign in:

        ```bash
        gcloud init
        gcloud auth login
        gcloud auth application-default login
        ```

        `gcloud init` picks your account and default project, `gcloud auth login` signs in the `gcloud` tool, and `gcloud auth application-default login` creates the application default credentials (ADC) JetStream uses for uploads. Each one opens a browser window for your Google sign-in.

    Restart JetStream after installing the SDK. **Settings** shows what's missing.

## Windows

=== "Portable (recommended)"

    [Download the Windows portable ZIP from Releases](https://github.com/MichaelAkridge-NOAA/jetstream-desktop/releases)

    If no release is published yet, use the Windows portable artifact from a successful [Actions run](https://github.com/MichaelAkridge-NOAA/jetstream-desktop/actions/workflows/desktop.yml).

    1. Unzip it anywhere: your Documents folder, a shared drive, or a USB stick.
    2. Run **JetStream.exe**. Nothing is installed, and no administrator rights are needed.

    !!! tip "JetStream.exe won't start or is blocked"
        On some systems Windows blocks programs from a downloaded ZIP. Right-click the downloaded ZIP (before unzipping) or **JetStream.exe** → **Properties**, tick **Unblock** at the bottom of the **General** tab, and click **OK**. Unblocking the ZIP before extracting unblocks everything inside it.

    Job history, logs and the upload manifest stay in the **JetStreamData** folder next to the program, so the whole folder can travel with you.

=== "Installer"

    [Download a Windows installer from Releases](https://github.com/MichaelAkridge-NOAA/jetstream-desktop/releases).

    Adds JetStream to the Start menu. Data is kept in `%LOCALAPPDATA%\JetStream`.

!!! note "Windows protected your PC"
    JetStream isn't code-signed yet, so Windows SmartScreen (and sometimes Chrome) warns about it.
    Choose **More info → Run anyway**. Signing is planned.

Windows 10 and 11 include the WebView2 runtime JetStream needs.

## macOS

1. Download the macOS `.dmg` from [Releases](https://github.com/MichaelAkridge-NOAA/jetstream-desktop/releases). The build is for Apple silicon Macs (M1 and later); Intel Macs aren't supported yet.
2. Open the disk image and drag **JetStream** to **Applications**.
3. Open JetStream from Applications. Its data is kept in `~/Library/Application Support/JetStream`.

!!! note "macOS security warning"
    The app is signed ad hoc but not with an Apple Developer ID or notarized, so the first time you open it macOS says it can't verify the developer. Only proceed if you trust the source: click **Done**, then open **System Settings → Privacy & Security**, scroll to **Security**, click **Open Anyway** next to JetStream, and confirm. After that it opens normally.

    If macOS says JetStream "is damaged and can't be opened" (builds before 0.2.11), move it to Applications and run `xattr -cr /Applications/JetStream.app` in Terminal, then open it again.

JetStream finds the Google Cloud SDK in your shell's `PATH`, Homebrew, or `~/google-cloud-sdk`, even when opened from Finder. If Settings still says gcloud isn't installed, start JetStream from a terminal with `open -a JetStream`.

Closing the window keeps JetStream running so uploads continue. Click its Dock or menu bar icon to bring it back; quit from the menu bar icon.

## Linux

=== ".deb (Debian, Ubuntu)"

    [Download the Linux .deb from Releases](https://github.com/MichaelAkridge-NOAA/jetstream-desktop/releases).

    ```bash
    sudo apt install ./JetStream_<version>_amd64.deb
    ```

    Installs JetStream with what it needs (WebKitGTK 4.1). Ubuntu 22.04 or newer.

=== "AppImage (most distributions)"

    [Download the Linux AppImage from Releases](https://github.com/MichaelAkridge-NOAA/jetstream-desktop/releases).

    ```bash
    chmod +x JetStream_<version>_amd64.AppImage
    ./JetStream_<version>_amd64.AppImage
    ```

=== "Portable zip"

    [Download the Linux portable ZIP from Releases](https://github.com/MichaelAkridge-NOAA/jetstream-desktop/releases). Unzip it and run `./JetStream`.
    Needs WebKitGTK 4.1 (`sudo apt install libwebkit2gtk-4.1-0` on Ubuntu and Debian).

The tray icon needs a desktop with AppIndicator support (on GNOME, the AppIndicator extension).

## You'll also need

- **Google Cloud SDK** (`gcloud`), installed and signed in, including `gcloud auth application-default login`. See [Before you install](#before-you-install-google-cloud-sdk).
- Access to a Google Cloud Storage bucket. See [For IT and admins](admins.md#permissions) for the permissions.

## Updating

JetStream checks once a day for a newer release and says so at the bottom of the sidebar and in **Settings → About**, with links to download it. Nothing is downloaded or installed on its own.

Windows and Linux portable copies with a known build number can also be offered a newer build of the same version when the matching ZIP is attached to a published release. Development builds in Actions are not checked. Installed and macOS copies are notified about newer versions only.

This check is unauthenticated and cannot see releases in a private repository. It requires a publicly accessible, published desktop release.

Older builds check the previous repository and may not see releases here. Download a newer build from the desktop releases page manually to move to the new update channel.

- **Installer:** run the new installer.
- **macOS:** open the new disk image and replace JetStream in Applications.
- **Portable:** unzip the new version, then quit JetStream from its tray icon before moving or copying **JetStreamData** from the old copy into the new folder. The update notice's **Show data folder** button locates it. Keep a backup of the old folder until the new app starts successfully.

Back up your data before updating. Drafts and prereleases do not appear in the app's update check.

After an update, JetStream shows **What's new** once.

![Update available](assets/screens/update.webp){ .screen }
