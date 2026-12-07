# 検証レポート：撮影範囲、出力、設定の失敗時整合性

Takumi Screen Capture Software（TSCS）の検証記録。

## 矩形選択：マウスを離してから撮影

選択中は半透明の枠を表示するだけで、画素は取得しない。有効な左ボタン解放を受けたら、選択画面を隠し、`DwmFlush` の成功後に選んだ矩形だけを `BitBlt` で取得する。

[`src/drag.rs`](../src/drag.rs) は Win32 から独立した、実アプリと共通の選択状態を持つ。プレビューは `Region` のみを返す。矩形選択からプラットフォーム層の `ScreenArea::rectangle` に渡す `CaptureRegion` は、`Drag::end` に解放座標を渡し、始点と非空の矩形が揃った場合にだけ作られる。

Kani 0.68.0 / CBMC 6.11.0 で既存分を含む5ハーネスが成功した。撮影確定に関わる検証は次のとおり。

| ハーネス | 検証した性質 |
|---|---|
| `only_valid_release_commits_once` | 任意のモニター寸法・開始位置・途中の移動位置・解放位置（またはキャンセル）。矩形は解放位置から決まり、キャンセル・未開始・空範囲では撮影要求が出ず、同じドラッグを二重に確定しない。矩形の非空性・所属条件は `drag_membership` が検査する。 |
| `read_requires_hidden_overlay` | 実アプリが呼ぶ `Drag::finish_with_capture` を対象に、任意のドラッグ入力と、非表示・合成待ち・画素取得の成否を組み合わせる。各処理の呼び出し順と回数、失敗の伝播、成功時だけ画像を返すこと、失敗後に遅れて届いた解放で再撮影しないことを検査する（0/393 failed）。 |

`bash scripts/verify-core.sh kani` で実行できる。`negative` は隔離コピーで合成待ちのエラーを無視する変更を入れ、`read after a failed compositor wait` の失敗を確認する。通常の `cargo test` にも合成待ち失敗時の回帰テストがある。

形式検証では Win32 呼び出しを成否のある処理としてモデル化している。実際の Win32 イベントの配送、`DwmFlush` 後に見えるフレーム、選択枠の写り込みがないことまでは保証しない。そこは [実機チェックリスト](acceptance.md) で確認する。

## 旧方式の検証記録

以下は撮影開始時にモニターを静止画にしていた時点の記録。基準は `main@8a00a19`（開始時の変更なし）。Windows/MSVC で従来の14テスト、fmt、Clippy、debug build がすべて通るところから開始した。検証で **2件の欠陥**を再現・修正した。修正後は Windows で22テスト、Linux で同じ画像コアの5テストが成功した。以下はローカル実測であり、GitHub Actions や対話操作の結果ではない。

## 何を仕様としたか

公開物は Windows の常駐 EXE（`publish = false`）であり、外部向けの安定した Rust SDK はない。[操作説明](../README.ja.md)・[受け入れ条件](acceptance.md)・Win32 の DIB/レジストリ形式を基準に、画面描画の見た目よりも「選んでいない情報を出力しない」「失敗しても再試行できる」を優先した。

```text
トレイ／登録済みキー → session::start → GDI::freeze → Selection::complete
   → 確定した Pixels のみ → QuickCopy: CF_DIB ／ Annotate: Editor
   → Editor::flattened（原寸・確定注釈のみ） → CF_DIB または一時 PNG → 置換
```

| 優先度・境界 | 契約・調査した根拠 | 検証方法 |
|---|---|---|
| 高：領域・画像長 | `pixels.rs` の `Region::between` は端点を含む/含まない半開区間をクリップする。`Pixels::crop` は逆に、空・越境・端点加算失敗なら切り詰めず拒否する。画像は非空、上から下へ BGRA、α=255、長さ `4wh`、128 MiB 以下。`selection.rs` の `complete(self, …)` は元のモニター画像を消費し、空なら何も渡さない。 | セル集合との照合、境界例、Kani、Miri、Mutation |
| 高：設定と所有権 | `session/hotkeys.rs` の V1 DWORD は2操作を一括保存する。`Bindings::apply` は検証 → 不足分だけ仮登録 → 保存 → 確定。起動時の部分成功は許すが、変更失敗時は旧登録と経路が残る。`Registration::drop` が解除する。 | 実レジストリの専用キー、バイト列と操作列の proptest、故障注入 |
| 高：ネイティブ境界 | `platform/capture.rs` では検証済み寸法の32bpp DIBSection を選択し、BitBlt/Flush 後にバイトを所有する Vec にコピーし、選択を戻して解放する。GDI の取得は負の高さ（top-down）、`platform/clipboard.rs` の CF_DIB は正の高さ（bottom-up）。`Global` は転送成功時だけ HGLOBAL の所有権を手放す。 | ヘッダー全体・全行の照合、Windows でロック数・ブロックサイズ・内容を確認。実デスクトップ／クリップボード不使用 |
| 高：出力の失敗 | `editor/mod.rs` の draft・compare は表示専用。`png_file.rs` は1行ずつ RGB に変換し、同じディレクトリで書き込み・flush・sync 後に persist。`session.rs::save_selected` はキャンセル時に描画もしない。 | WIC/Direct2D 合成、PNG デコード、途中書き込み・宛先ロック・再試行 |
| 実機向き：ライフサイクル | `main.rs` の単一起動・STA メッセージループ、`session.rs` の `Live`、`session/overlays.rs` の選択・プレビュー、`gpu.rs` のデバイス再作成、`editor/view.rs` の DPI レイアウト。文書は Rc、GPU キャッシュキーは Weak。別ワーカでなく、UI スレッドでの再入（モーダルダイアログ、capture 解放など）が主な競合源。 | コード調査・既存の非表示ダイアログ試験まで。再入・実機全体は未検証 |

`src/lib.rs` は実アプリが使う `pixels` モジュールを公開する小さな検証入口。検証用にアルゴリズムを複製していない。画像寸法とバッファは private にし、Win32 `BITMAPINFO` の組み立ては GDI 側に置いた。Windows へのエラー変換は従来どおり `E_INVALIDARG`。`proptest` は dev-dependency のみ。`build.rs` と `winresource` によるアイコン・設定画面のリソース埋め込みは変更していない。

## 再現できた欠陥

1. **`Region::between` の panic**。キャンバスを広げても既に内側の1セルのドラッグが変わらない性質を試すと、`(1,0) → (0,1), w=1, h=2147483648` まで shrink した。上限を `u32` から `i32` にキャストすると負数になり `clamp(0, 負数)` が panic していた。負の座標だけ先に0にして、正の上限比較を `u32` で行う修正。入力値を制限する修正ではない。**有効な Pixels の寸法は画像長の上限によりここまで大きくならない**ため、通常撮影でのクラッシュを観測したわけではない。seed は `proptest-regressions/pixels/properties.txt` に保存した。
2. **短い REG_DWORD を有効な設定と誤認**。テスト専用の HKCU キーに型は DWORD、内容は `[VK_F1, 0, VK_F8]` の3バイトを置くと、修正前は読込成功。`RegGetValueW` のステータスと型だけを見て、ゼロ初期化した残り1バイトを入力として解釈していた。実際に返った長さが4バイトでなければ `unpack` しない。壊れた設定は既存の警告・既定値経路に戻せる。未設定時の既定値、正常な上書き・再読込も同じテストで確認した。

## テストが何を検出するか

- `src/pixels/properties.rs`：小さいキャンバスの全セルに対し両軸の向き別半開区間への所属を直接判定し、選択セル数と面積も照合。ランダムな非正方形画像を含め、独立に元画像を1セルずつ選別した行列と crop の全 BGRA・DIB の全40ヘッダー byte・逆順の全行を比較する。`u32::MAX` 近傍の端点、ゼロ寸法、長さ不一致、128 MiB の直上と上限ちょうどは巨大な画像を確保せずテストする。
- `src/session/hotkeys.rs`：有効なキーも混ぜた DWORD 生成（全一様乱数ではほぼすべて無効になる）で受理条件・バイト順・再エンコードを検査。4種類のキーについて1～64回の操作列を生成し、重複、入れ替え、起動時の欠員、他アプリとの競合、保存失敗を組み合わせた。独立モデルは登録リストを操作せず、**必要なビット集合を一括取得でき、かつ永続化できた場合だけ**状態を更新する。各操作後の保存試行・成功/失敗・設定・全キーの配送先・実際に保持する模擬リースと、終了後の全解放を検査する。
- 外部境界：2本目の矢印が draft の間にエクスポートし、キャンセル後の遅い button-up や比較表示でも確定済み出力と全 byte 一致することを確認。Windows の共有禁止ハンドルで PNG の**最終置換**だけを失敗させ、旧ファイルと一時ファイル数を確認、ロック解放後に同じ画像で成功して復号色が合うことまで確認した。

### Mutation Testing（Windows、cargo-mutants 27.1.0）

同じ役割の関数群を固定して比較した。対象は `scripts/verify-mutants.ps1` の `-f` と `-F` に記載（ヘッダー関数のみ `Pixels::info` → `bitmap_info` に移動）。比較対象は全リポジトリのスコアではない。寸法や bytes の意図的な破壊を OS に渡さないため、**変異試験に限り** Direct2D 合成テストと HGLOBAL の生ポインタ読取テストを実行しない。通常スイートから除外したテストはない。

| 実装・テスト | 生成 | caught | missed | コンパイル不可 | timeout | caught / 実行可能 |
|---|---:|---:|---:|---:|---:|---:|
| `8a00a19` | 94 | 68 | 23 | 3 | 0 | 68/91 (74.7%) |
| 修正・テスト追加後 | 94 | 89 | 2 | 3 | 0 | 89/91 (97.8%) |

元の生存23件の内訳：

| 場所 | 元 → 後 | なぜ通っていたか／判定 |
|---|---:|---|
| `Region::between` | 3 → 0 | 両軸同時に空な例だけでは、片軸だけ空を許す `>=` / `\|\|` が残る。集合と空性を別々に照合。 |
| `Pixels::len_for` | 8 → 0 | 小さな正常画像だけでは、ゼロ寸法の条件結合・上限の包含・上限定数の算術変更が観測できない。 |
| `Pixels::crop` | 2 → 0 | 有効な領域しか渡さず、片軸だけの越境を拒否する性質が不足。 |
| GDI ヘッダー | 9 → 1 | 元は CF_DIB の検査であり、取得側のヘッダーを検査していなかった。残りは `biCompression` の指定削除：ゼロ初期値と `BI_RGB.0` は同じ **0**。等価。 |
| `Shortcut::validate` | 1 → 1 | `CTRL \| ALT` → `CTRL ^ ALT`。修飾キーは互いに重ならないビットなので等価。 |

コンパイル不可3件は Region / Pixels / Mode に存在しない `Default` で戻り値を生成するツール上の制約。検出扱いにはしていない。等価2件もフィルタで隠していないため、今回の `cargo mutants` の終了コードは **2**。個々の diff、ログ、分類は再実行時の `target/verification/mutation/mutants.out/` で確認できる。

### Kani と負の対照

WSL Ubuntu 24.04、x86_64、standalone Kani 0.68.0 / CBMC 6.11.0。`src/pixels/proofs.rs` から **実際の関数**を呼ぶ。`kani::assume` なし。

| ハーネス | 入力・検証範囲 | 結果 | 隔離コピーにだけ入れた欠陥 → 失敗した条件 |
|---|---|---|---|
| `drag_membership` | 任意の `i32` 端点2組、`u32` 寸法2つとセル座標。両向き区間の所属を `i64` で判定し、領域非空・包含・所属一致・端点加算を検査。ループなし。 | 0/155 failed | 幅ゼロを通す `>=` → `r.w > 0` |
| `image_length` | 任意の `u32 × u32`。受理なら正で128 MiB 以下、4の倍数、画素数と一致。拒否なら0か上限超過。ループなし。 | 0/73 failed | 上限ちょうどを拒否 → Err の事後条件 |
| `crop_on_two_rows` | **3×2 の画像に限る**。24個の任意のバイト、全 `u32` 矩形、任意の結果セル。端点は `u64` で照合、拒否/受理の両方向、寸法・長さ・元座標の BGR・α・添字を検査。unwind 8（展開不足チェックあり）。 | 0/632 failed、内部チェック7 unreachable | αを254に正規化 → 有効な結果セルの `== 255` |

初期の crop ハーネス（2重ループで全出力を走査、unwind 32）は420秒で打ち切り、**その試行は証明結果に含めない**。最終版は任意の1セルを記号化することで、セルの全称性や矩形入力域を狭めずに完走した。Kani は `caller_location` と foreign function の未対応構文を報告したが、到達時に失敗するチェックを無効化していない。上表の負の対照は、コンパイルエラー等を成功扱いせず、指定のアサーション失敗を確認する。これらは OS/GPU、アロケータ枯渇、任意サイズの画像処理全体を証明するものではない。

別に Windows の隔離コピーで `save(wanted)?;` を `let _ = save(wanted);` に変え、`updates_match_transaction_model` 単体の失敗も確認。seed 42 の縮小例は `startup_blocked=0, ops=[(0,1,0,false)]`（既存ペアの保存失敗を成功と誤報）。意図的欠陥は作業ツリーに残していない。

### Miri・Fuzz・未検証範囲

- **実行**：Linux の画像コアの既存・追加5テストを Miri `nightly-2026-11-21`（`c7d5ba59d8`）、prop 各12例＋保存 seed で完走。未定義動作の報告なし。proptest が回帰ファイル・環境にアクセスするため `-Zmiri-disable-isolation` を使用。全経路の UB 不在証明ではない。
- **非適用**：Win32 メッセージ引数の raw pointer、GDI が返す bits、HGLOBAL、COM や Direct2D は Linux の Miri 対象ではない。スタブの成功を実 OS の保証としない。Windows で非表示リソース・WIC・HGLOBAL・一時ファイル・専用レジストリキーを使った統合試験を実行した。
- **Fuzz 未実行**：任意ファイルを読み込む独自デコーダやプロトコルはない（PNG は出力のみ）。主要な外部入力は固定長設定と操作列で、受理/拒否や状態を検査できる構造化 proptest を優先した。画像インポート対応時はサイズ制限・メモリ予算付きの fuzz を再検討する。
- **未確認・仕様の限界**：DPI の異なる実モニター端でどのピクセルまでドラッグできるか、実際のフォーカス復帰、デバイス喪失や他プロセスによるクリップボード競合、プロセス強制終了・電源断時の耐久性は未試験。`EmptyClipboard` 後の転送失敗で旧クリップボード内容まで復元する契約はない。空の選択で旧画像を変えないことと、有効な選択のコピー失敗時に**新しい画像を再試行可能にする**ことは区別した。注釈の最小ドラッグ距離や閾値ぴったりの UX は明文化されておらず仕様化していない。次は [実機チェックリスト](acceptance.md) の異 DPI とコピー失敗・再試行を優先する。

## 再現手順

通常開発・既存 Windows CI（検証時 Rust/Cargo **1.100.1**, `x86_64-pc-windows-msvc`, SDK・C++ Build Tools、proptest **1.12.0** は `Cargo.lock` 固定）：

```powershell
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
# 追加探索（実行済み）：各 property の例数を増やす。通常はランダム seed。
$env:PROPTEST_CASES='2048'; $env:PROPTEST_RNG_SEED='42'; cargo test --locked
Remove-Item Env:PROPTEST_CASES, Env:PROPTEST_RNG_SEED
```

リリース前・任意実行の Windows Mutation Testing（本番ソースへの `--in-place` は使わない）：

```powershell
cargo install --locked --version 27.1.0 --root target/verification/tools cargo-mutants
$env:PATH="$(Resolve-Path target/verification/tools/bin);$env:PATH"
.\scripts\verify-mutants.ps1
```

比較元は `git archive 8a00a19` を**別の空ディレクトリ**に展開して、そこで上記スクリプト内の `cargo mutants` コマンドを実行する（regex は旧名 `Pixels::info` も含む）。プロジェクト全体にランダムな変異を入れて Windows API 呼び出しまで試すコマンドではない。

### WSL で Kani を実行する

動作確認環境は **WSL の Ubuntu 24.04（x86_64）／Kani 0.68.0**。Ubuntu 自体が必須というわけではない。Windows ネイティブではなく WSL 側で実行し、検証するのは Win32 に依存しない `src/lib.rs` のコードだけ。

**Windows 側（PowerShell、リポジトリ直下）：**

```powershell
wsl --list --verbose
wsl -d Ubuntu-24.04
```

`-d` の値は一覧に表示される名前に合わせる。Ubuntu 24.04 が未導入なら `wsl --install -d Ubuntu-24.04` で導入できる。

**WSL 側（Bash、`Cargo.toml` と `scripts/` があるディレクトリ）：** Rust/Cargo は WSL 側に `rustup` で用意する。必要なら `cd "$(wslpath 'C:\path\to\repo')"` で移動する（パスは実際の場所に置き換える）。

```bash
# 初回のみ。すでに Kani 0.68.0 を導入済みなら不要。
cargo install --locked --version 0.68.0 kani-verifier
cargo kani setup

kani --version
bash scripts/verify-core.sh kani
# 任意：意図的な不具合を検出できるか確認（Python 3 が必要）
bash scripts/verify-core.sh negative
```

`kani` が見つからない場合は、まず WSL 側の `~/.cargo/bin` が `PATH` にあるか確認する。`~/.kani/kani-0.68.0/bin` に展開済みで `kani` コマンドだけがない環境では、次の設定を現在の Bash に限って使える。

```bash
export PATH="$HOME/.kani/kani-0.68.0/bin:$PATH"
kani() { kani-driver "$@"; }
export -f kani
```

検証スクリプトは WSL 側の一時ディレクトリにソースをコピーし、終了時に削除する。`negative` が変更するのもコピーだけ。

### Linux / WSL でコアテストと Miri を実行する

```sh
cargo test --locked --lib
rustup toolchain install nightly-2026-11-21 --profile minimal --component miri --component rust-src
bash scripts/verify-core.sh miri
```

通常の push/PR は既存 Windows CI で全テストを実行する。重い Linux 検証用に `Verify image contracts` (`workflow_dispatch`) を用意した。上記のローカル実行結果と区別し、このリモート workflow 自体は未実行。
