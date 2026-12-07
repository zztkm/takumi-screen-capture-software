# TSCS のインストーラーと配布

Takumi Screen Capture Software（TSCS）は、Windows 10/11 向けの x64 インストーラーを Inno Setup で作成します。

## バージョニング

[CalVer](https://calver.org/) の `YYYY.MM.MICRO` を使います。`YYYY.MM` はリリース年月（UTC）で、月はゼロ埋めしません。`MICRO` はその月の正式版の番号で、`0` から始まります（Windows のファイルバージョン形式に合わせて上限は `65535`）。

- 正式版 `2026.12.0` に向けた開発版は `2026.12.0-dev` → `2026.12.0-dev.1` → `2026.12.0-dev.2` の順です。開発版を出すだけでは `MICRO` は上げません。
- 同じ月の次の正式版に向けた開発は `2026.12.1-dev` から始めます。正式版の公開が決まるまでは `-dev` 系の接尾辞を維持します。
- バージョンの正本は `Cargo.toml` です。採番を変えるときは `Cargo.lock` も更新します。タグ名は `2026.12.0-dev` のようにバージョンと同じ文字列とし、先頭に `v` を付けません。タグの CI は表記が一致しなければインストーラーを生成しません。

## ビルド

Windows で Rust stable（MSVC）、Visual Studio C++ Build Tools、Windows SDK、[Inno Setup](https://jrsoftware.org/isinfo.php) 6.3 以降を用意し、リポジトリ直下の PowerShell で実行します。

```powershell
.\scripts\build-installer.ps1
```

必要なら `-IsccPath` で `ISCC.exe` の場所を指定できます。スクリプトは `Cargo.toml` のバージョンを読み、VC++ ランタイムを静的リンクした x64 版 `tscs.exe` をビルドします。利用者が Rust や VC++ 再頒布可能パッケージを別途インストールする必要はありません。

出力は `target\installer\TSCS-Setup-x64.exe` です。GitHub Actions の Windows ワークフローでは同じ手順でビルドされ、成果物 `TSCS-Setup-x64` として取得できます。

## インストール・更新

- 管理者権限は不要です。既定のインストール先は `%LOCALAPPDATA%\Programs\TSCS` です。
- スタートメニューと「インストールされているアプリ」に **TSCS** が登録されます。ログイン時の自動起動は登録しません。
- 更新・削除の前に未保存の画像を保存し、通知領域から TSCS を終了してください。セットアップは TSCS を強制終了しません。無人実行で起動中の TSCS を検出した場合は中断します。
- アンインストールしても、ショートカット、PNG 保存の初期フォルダー、更新チャネルの設定（`HKCU\Software\Capture Studio`）と保存済みの画像は残ります。

正式版の配布前に、開発ツールの入っていない Windows の標準ユーザーで、初回インストール、スタートメニューからの起動、旧版からの上書き更新、アンインストールを確認します。上書き後にショートカット設定が残ることと、TSCS の起動中に無人更新・削除が中断することも確認します。

## GitHub Releases と WinGet

バージョン更新が `main` に入ってから、`Cargo.toml` のバージョンと同じタグを付けて push します。通常のブランチへの push や PR では公開しません。

```powershell
git switch main
git pull --ff-only
git tag -a 2026.12.0-dev.1 -m "TSCS 2026.12.0-dev.1"
git push origin refs/tags/2026.12.0-dev.1
```

上記はバージョンを `2026.12.0-dev.1` に更新した場合の例です。[Windows CI](../.github/workflows/windows.yml) が成功すると、未署名の `TSCS-Setup-x64.exe` を GitHub Release に添付し、SHA-256 をリリースノートに掲載します。タグが指すコミットが `main` に含まれていない場合は公開しません。

`-dev` と `-dev.N` は **Pre-release** として公開します。接尾辞なしのタグを push すると正式版が公開されるため、正式公開を決めたときだけ付けてください。既存のリリースや添付ファイルは上書きしません。

### アプリからの更新確認

通知領域の「更新を確認…」は GitHub Releases の公開情報を取得し、`TSCS-Setup-x64.exe` が添付されている新版を案内します。既定の「正式版のみ」は開発版を除き、「開発版も含む」は両方から探します。公開日ではなく CalVer で比較し、同じ `YYYY.MM.MICRO` の正式版はその開発版より新しいとみなします。

アプリはリリースページを開くまでです。ダウンロード、リリースノートの SHA-256 の確認、TSCS を終了してからのインストールは手動で行います。

### WinGet

WinGet には正式版を登録します。公開した EXE の HTTPS URL とリリースノートの SHA-256 を使い、[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) にマニフェストを提出します。

マニフェストではパッケージ ID を `zztkm.TakumiScreenCaptureSoftware`、表示名を `TSCS`、`InstallerType` を `inno`、`Scope` を `user`、`Architecture` を `x64` とします。WinGet が手動インストール済みの版を識別できるよう、`AppsAndFeaturesEntries` の `ProductCode` に `{59D11EBD-191A-46E4-9922-C10EBDDC0040}_is1` を指定します。これに対応する Inno Setup の `AppId` はバージョン間で固定します。

WinGet への登録はまだ行っていません。登録後は `winget install --id zztkm.TakumiScreenCaptureSoftware --exact` でインストールできます。
