# TSCS

[日本語版](README.ja.md)

![A blue frame and a vermilion arrow](assets/capture-studio.png)

**Takumi Screen Capture Software (TSCS)** is a Windows system tray app for taking screenshots and recording your screen. You can copy a screenshot as-is, or add annotations such as arrows before copying or saving it.

## Install on Windows

Download `TSCS-Setup-x64.exe` from [GitHub Releases](https://github.com/zztkm/takumi-screen-capture-software/releases) and run it on Windows 10 or 11 (x64). Administrator privileges are not required. Launch **TSCS** from the Start menu. To uninstall it, use **Installed apps** in Windows Settings (**Apps & features** on Windows 10). Before updating or uninstalling, open the TSCS tray menu and select **Exit**.

In this guide, TSCS menu and button labels are translated into English; the app displays them in Japanese.

Versions ending in `-dev` or `-dev.N` are development builds. The planned WinGet package ID is `zztkm.TakumiScreenCaptureSoftware` (not yet published).

### If SmartScreen shows a warning

The TSCS installer is unsigned, so Microsoft Defender SmartScreen may display “Windows protected your PC.” Continue only if you downloaded the installer from the official GitHub Releases page and its SHA-256 matches the value in the release notes. To check the hash, run `Get-FileHash .\TSCS-Setup-x64.exe` in PowerShell from the download folder.

1. Select **More info** (「詳細情報」), marked with a red arrow in the screenshot.

   ![A red arrow points to the More info link in SmartScreen](assets/install/smartscreen-more-info.png)

2. Confirm the app name is `TSCS-Setup-x64.exe`, then select **Run anyway** (「実行」), outlined in red. When setup opens, follow the on-screen instructions.

   ![A red box outlines the Run anyway button in SmartScreen](assets/install/smartscreen-run-anyway.png)

## Check for updates

Select **Check for updates…** from the TSCS tray menu to look for a newer version on GitHub Releases. If an update is available, you can confirm that you want to open its release page in your browser. Downloads and installation are manual.

| **Update channel** | Releases checked |
|---|---|
| **Stable only** (default) | Stable releases only |
| **Include development builds** | Stable releases and `-dev` / `-dev.N` builds |

The channel is saved per user. Switching back to the stable channel does not prompt you to downgrade. TSCS connects to GitHub only when you select **Check for updates…**.

## Usage

TSCS starts in the Windows notification area without opening the editor. Open the TSCS tray menu, choose **Copy image**, **Capture with annotations**, or **Record**, then choose what to capture.

| Capture target | How to select it |
|---|---|
| **Rectangular selection** | Drag to select an area on the monitor under the pointer, then release to confirm. |
| **Select a window…** | Hover over a window to outline it, then left-click to confirm. If another window partially covers it, click the visible portion to capture only the selected window. Minimized windows cannot be selected. |
| **Full screen** | Captures an entire monitor, including the taskbar. If you have multiple monitors, choose one from the list. |

| Action (default shortcuts) | Result |
|---|---|
| **Ctrl+Shift+C**, then drag to select an area | Release to capture and copy the selected area. Press **Ctrl+V** in your chat or another app to paste it. A brief preview appears without taking focus; click it to edit. |
| **Ctrl+Shift+F8**, then drag to select an area | Opens the editor without changing the clipboard. Draw an arrow, press **Ctrl+C** to copy the finished image, then return to the app where you want to paste it. |
| **Ctrl+S** / **Save PNG** | Opens the Windows Save dialog. Canceling leaves your edits intact. |
| Tray menu → **Open last image** / **Save last image as PNG…** | Edit or save the last screenshot even after the preview disappears. |
| Tray menu → **Record** | Recording starts when you confirm the target. Select **Stop recording and save…** to choose the MP4 filename and location. |
| Close the editor / Tray menu → **Exit** | Closing the editor with **×** leaves TSCS running in the tray. **Exit** unregisters the hotkeys and discards the image held by the app. |

While selecting a window, **Alt+Tab** or **Win+Tab** temporarily hides the picker (experimental). With **Win+Tab**, the picker resumes automatically if TSCS can detect that switching has finished on the same virtual desktop.

**Known issue:** In testing, TSCS could not detect when an **Alt+Tab** switch finished, so the picker did not resume automatically. To resume, left-click the TSCS tray icon after switching. To cancel instead, right-click the icon and select **Cancel window selection**.

Press **Esc** or right-click to cancel rectangular or window selection. Press **Esc** to dismiss the monitor list. In the editor, use **1** for the arrow tool and **2** for the rectangle tool, **Ctrl+Z** to undo, **Tab** / **Shift+Tab** to move between controls, and **Space** / **Enter** to activate the focused button. **Compare with original** changes only the preview. Copies and PNG exports always include the full-size image and all committed annotations.

## Copy a HEIC photo as an image

After installation, right-click one photo in Explorer and choose **Send to → TSCS - Copy image** (on Windows 11, open **Show more options** first). Paste into a post on X with **Ctrl+V**. TSCS doesn't need to be running.

- Download iCloud photos first if needed. HEIC decoding may require the Windows HEIF Image Extensions and HEVC Video Extensions.
- Only pixels are copied, without photo metadata. The original is unchanged. Photos exceeding 128 MiB decoded are resized to 4096 px on the longer edge.
- Command line: `tscs.exe --copy-image "C:\Photos\IMG_0001.HEIC"`.

## Change capture and recording shortcuts

In the TSCS tray menu, select **Shortcut settings…**, choose the modifiers and key for **Copy region**, **Capture with annotations**, or **Start/stop recording**, and click **Save**. Changes take effect immediately and persist across restarts. To restore the defaults, select **Restore defaults** and then **Save**. Canceling leaves your settings unchanged.

**Start/stop recording** is unassigned by default. Once assigned, the shortcut opens the rectangular selection picker. Press it again while recording to stop and choose the MP4 filename and location. Set the key back to **Unassigned** to disable the shortcut. You can still record from the tray menu.

Keys A–Z and 0–9 require Ctrl or Alt. F1–F11 and Print Screen can be assigned without modifiers. The editor shortcuts Ctrl+C, Ctrl+S, and Ctrl+Z cannot be changed here. If you assign the same shortcut to multiple actions, or if it conflicts with Windows or another app, TSCS keeps your previous settings. Shortcut settings apply only to the current user. Existing capture shortcuts carry over, and the registry key remains `HKCU\Software\Capture Studio`.

## Change the default save folder

| Format | Default folder | Tray menu command |
|---|---|---|
| PNG (screenshots) | Windows **Pictures** folder | **Set default PNG save folder…** |
| MP4 (recordings) | Windows **Videos** folder | **Set default MP4 save folder…** |

Select a folder and click **Use this folder**. Settings are saved separately for each format and each user, and persist across restarts. The PNG setting applies to both the editor and the tray menu. Choosing a different location in the Save dialog does not change the setting.

If you use the tray command to reset the folder for a format, or if the configured folder becomes unavailable, TSCS uses the default shown above. If Pictures or Videos is also unavailable, the Save dialog opens in a location chosen by Windows.

## Recording

- With the editor closed, select **Record** from the tray menu and choose a target. No recording starts if you cancel the selection. Select **Stop recording and save…** to stop and choose the MP4 filename and location. If you cancel the Save dialog, the recording is kept. You can then select **Save recording…** or **Discard recording…** from the tray menu. Save or discard the pending recording before starting a new one.
- To stop without keeping the recording, select **Stop recording and discard…**, then confirm with **Yes**. TSCS deletes the temporary file without asking for a filename or location. Select **No** to continue recording.
- Recordings are **SDR H.264 MP4 files with no audio**. TSCS does not impose its own minimum or maximum recording resolution. Supported dimensions depend on your GPU and H.264 encoder; unsupported sizes return an error. The target is 30 fps, but larger capture areas require more resources and actual frame rates may be lower. Frames with odd dimensions are padded with black pixels on the right or bottom as needed. Region and full-screen recordings include any windows or recording controls visible in the capture area.
- If you close, minimize, or resize the target window during window recording, TSCS stops recording automatically. You can save any footage already captured.
- Recording requires Windows Graphics Capture and the Media Foundation H.264 encoder. On Windows N editions, the Media Feature Pack is required. Window screenshots also require Windows Graphics Capture, but rectangular and full-screen screenshots do not.
- TSCS writes recordings to the Windows temporary folder while recording. It creates the MP4 at the chosen location only when you save, and never overwrites an existing file. If saving fails, you can choose another location while TSCS is still running.

## Saving and limitations

- TSCS takes a screenshot only after you confirm the target. During rectangular selection, the desktop remains live behind a translucent overlay. Only the selected area is captured, and only after you release the mouse button. **Screenshots stay in memory until you explicitly save them.** TSCS does not keep an automatic screenshot history or send screenshots over the network. Windows clipboard history is managed separately.
- TSCS writes PNGs to a temporary file in the destination folder and moves it into place after the write succeeds. If copying or saving fails, the last image and its annotations are kept.
- If a hotkey cannot be registered at startup, the tray menu marks it as **Not registered**. You can still capture from the menu and assign a different key under **Shortcut settings…**.
- TSCS does not support full-screen capture across multiple monitors, rectangular selections spanning monitors, protected video, HDR color management, audio recording, or saving editable projects.

## Development

See the [development guide](docs/development.md) for building, running, and testing from source, and the [distribution guide](docs/distribution.md) for creating installers and publishing releases. Both guides are in Japanese.
