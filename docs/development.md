# TSCS の開発ガイド

Takumi Screen Capture Software（TSCS）をソースからビルド・実行するための手順です。

## ソースから起動

Windows 10/11、Rust stable（MSVC）、Visual Studio C++ Build Tools と Windows SDK が必要です。リポジトリ直下の PowerShell で:

```powershell
cargo build --release --locked
.\target\release\tscs.exe
```

EXE は引数なしで起動できます。起動後は通知領域で待機します。操作方法は [README](../README.md#使い方) を参照してください。インストーラーを作る場合は [配布ガイド](distribution.md) を参照してください。

## ソース構成

| 場所 | 内容 |
|---|---|
| `src/main.rs`, `src/session.rs`, `src/session/` | 常駐・単一起動、ホットキー、範囲選択、非アクティブプレビュー、ウィンドウのライフサイクル |
| `src/platform/` | GDI による画面取得、CF_DIB クリップボード、Windows の保存／フォルダー選択ダイアログ |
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

範囲選択と画像コアは Linux/WSL でも `cargo test --lib --locked` で検証できます。検出した不具合、Mutation Testing の比較、Kani・Miri の適用範囲と再現手順は [検証レポート](verification.md) にまとめています。
