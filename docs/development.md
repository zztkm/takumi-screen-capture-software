# TSCS の開発ガイド

Takumi Screen Capture Software（TSCS）をソースからビルド・実行するための手順です。

## ソースから起動

Windows 10/11、Rust stable（MSVC）、Visual Studio C++ Build Tools と Windows SDK が必要です。リポジトリ直下の PowerShell で:

```powershell
cargo build --release --locked
.\target\release\tscs.exe
```

EXE は引数なしで起動できます。起動後は通知領域で待機します。操作方法は [README（日本語版）](../README.ja.md#使い方) を参照してください。インストーラーを作る場合は [配布ガイド](distribution.md) を参照してください。

## ソース構成

| 場所 | 内容 |
|---|---|
| `src/main.rs`, `src/session.rs`, `src/session/` | 常駐・単一起動、ホットキー、範囲選択、非アクティブプレビュー、ウィンドウのライフサイクル |
| `src/session/update.rs`, `src/session/update/` | 更新チャネル設定、GitHub Releases の照会、CalVer による新版の選択 |
| `src/session/targets.rs`, `src/session/window_picker.rs` | 撮影対象のトレイメニュー、カーソルでのウィンドウ選択と枠の表示 |
| `src/platform/capture.rs`, `src/platform/capture/` | カーソル下のウィンドウの判定、モニターの列挙、GDI による矩形・全画面の静止画取得、ウィンドウの静止画と録画で共有する Windows Graphics Capture |
| `src/platform/clipboard.rs`, `src/platform/save_dialog.rs` | CF_DIB クリップボード、Windows の保存／フォルダー選択ダイアログ |
| `src/session/recording.rs`, `src/platform/recording.rs`, `src/platform/recording/` | トレイの録画状態、NV12 変換、Media Foundation による H.264 / MP4 出力 |
| `src/editor/`, `src/gpu.rs` | 元画像座標の注釈モデル、Direct2D / DirectWrite の操作画面と原寸の合成。ウィンドウ描画は D3D11（必要なら WARP） |
| `src/pixels.rs`, `src/png_file.rs` | BGRA 画像の切り出しと PNG 書き出し |
| `assets/` | アプリアイコン。ICO は同梱済み。原画を変更したときだけ `uv run assets/make-icon.py` で再生成 |

## テスト

```powershell
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

テストは合成画像・一時ディレクトリ・テスト専用のレジストリキーを使います。利用者の設定やシステムクリップボードは変更せず、デスクトップも撮影しません。実機での受け入れ確認は [チェックリスト](acceptance.md) を参照してください。

Windows で H.264 エンコーダーを使う統合テストは `cargo test --locked platform::recording -- --ignored` で実行できます。合成フレームで MP4 の保存と破棄を確認し、デスクトップは撮影しません。旧サイズ制限外のテスト `encodes_outside_the_original_recording_size_limits` は、48 × 48 px と 4K に対応するエンコーダーが必要です。

Windows で実際の GitHub Releases API への接続も確認する場合は `cargo test --locked checks_public_releases_over_https -- --ignored` を実行します。通常のテストはネットワークに接続しません。

範囲選択と画像コアは Linux/WSL でも `cargo test --lib --locked` で検証できます。検出した不具合、Mutation Testing の比較、Kani・Miri の適用範囲と再現手順は [検証レポート](verification.md) にまとめています。

## ウィンドウ切り替えの診断ログ

**既知の問題（Alt+Tab）:** 検証環境では、短い Alt+Tab と Alt を長めに保持した場合の両方で `EVENT_SYSTEM_FOREGROUND` は届いたが、`EVENT_SYSTEM_SWITCHSTART` / `EVENT_SYSTEM_SWITCHEND` は記録されなかった。切り替え画面も汎用クラス `XamlExplorerHostIslandWindow` で、現行の補助判定では Alt+Tab の切り替え画面と識別できなかった。このため切り替え完了を検知できず、選択は一時停止のままになる。回避策は、切り替え後に通知領域の TSCS アイコンを左クリックして再開すること。Win+Tab での自動再開は実機で確認済み。

起動中の TSCS を通知領域から終了し、以下のように起動します。最初に「ウィンドウ指定…」を始めたときから、切り替え通知と自動再開を待っている理由を指定したファイルに追記します。ウィンドウ名や撮影内容は記録しません。環境変数が未設定ならログは出ません。

```powershell
$env:TSCS_SWITCH_TRACE = Join-Path (Get-Location).Path 'target/window-switch-trace.log'
Start-Process .\target\release\tscs.exe
Remove-Item Env:TSCS_SWITCH_TRACE
```
