# spec 02: MiniMax H3 プロンプト拡張 — I2VA 精度改善・FL2VA・15 秒マルチショット (Ref2VA)

**ID**: 02  
**Date**: 2026-12-13  
**Status**: Active (2026-12-13 Phase 1〜3 Done・Tauri 実機検証済み / Phase 4 H3 実生成比較待ち)  
**Target Model**: MiniMax H3 (Hailuo 3.0) — 最大 15 秒 / 2K / ステレオ音声同時生成 / プロンプト上限 7,000 字  
**Related**: `specs/01_promo_pipeline.md` (rev58, rev59, rev62, rev65), `data_contract.yaml` (`Scene.motion_prompt`, `ExportPackage.clipboard`)

---

## Goal

北極星 **「貼れば動く出力」** と **「動画そのものは作らない (スコープ外)」** を守りつつ、MiniMax H3 の公式プロンプトガイド (`VIDEO_PROMPT_WRITING_GUIDE_base_en.md` / `VIDEO_PROMPT_WRITING_GUIDE_ref_en.md`) に照らして、現在の I2VA 出力の欠陥を直し、H3 固有の 2 つのモード (**FL2VA** / **15 秒マルチショット Ref2VA**) を既存パイプラインを壊さずに追加する。

### 設計の原則
1. **既存の 1 シーン = 1 枚 = I2VA を正本として維持する** (rev59 の決定を覆さない)。拡張モードは既存の `ScenePlan` と生成済み参照画像から **LLM を再実行せずに Rust 純関数で組み立てる** (追加 LLM 費用ゼロ、過去の run にも効く)。
2. **画面忠実度 (failures #8) を最優先する**。「実スクショを参照画像として渡すとモデルが UI を発明する」罠を踏まないよう、UI 崩れリスクが高い遷移やモードには明示的な注意・推奨判定を添える。
3. **`promo.json` の後方互換を壊さない**。Track 1〜3 いずれも既存の `PromoJson` がそのまま読める形を保つ。

---

## 調査サマリ (2026-12-13 時点の一次資料)

| 項目 | 公式仕様 / ガイド | 現行実装 (rev65 時点) との差分 |
|---|---|---|
| 最新モデル | MiniMax H3 (Hailuo 3.0)。H4 / 3.1+ は未発表 | H3 I2VA 準拠済み |
| プロンプト上限 | **H3: 7,000 字** / Hailuo 2.3・02 Web UI: 2,000 字 | 1 シーン約 1,400 字で上限内。ただし上限の明文化が未反映 |
| オフスクリーン音声 | 人物あり: `while his/her lips remain completely closed` / **人物なし: `No person appears on screen, and no visible lips move.`** | 全カット一律で `while lips remain closed` を例示 (人物なしカットで顔を幻覚する誘因) |
| `<d>` 内の文言 | **逐語 (verbatim) 保持**。話者 `(S1)` に一貫した声質を付与 | LLM が `copy_text` を言い換える・声質がシーンごとに揺れる |
| 音響・BGM | 不要なら `N/A` 可。ナレーション明瞭化のため BGM の抑制・無ボーカル指定が有効 | `mood` カットにも一律キーボード打鍵音・クリック音が入る |
| 時間軸と終わり方 | 物理的変化の推移 + **終了状態 (ending state)** の明記 | rev58 にあった「終わり方」が rev62 で脱落 |
| ヘッダー分離 | アライメント行 + 空行 + 3 フィールド | `format_h3_scene_prompt` が `\n\n` のみ探索し、単一 `\n` で本文を消失するバグあり |
| FL2VA | 始点 `<Picture 1>` (0.00s) + 終点 `<Picture 2>` (`S.SS`s) の 2 枚指定 | 未対応 |
| Ref2VA / マルチショット | 最大 9 枚参照 (`subject_definitions` / `retention_analysis` / `detailed_description`) + タイムスタンプカット (`At 00:04.000, the camera cuts to ...`)、1 本最大 15 秒 | 未対応 |

---

## 機能仕様 (3 つの Track)

### Track 1: 現行 I2VA の公式ガイド完全準拠とバグ修正 (最優先)

LLM の指示 (`promo_core::prompts::scene_prompt`) と Rust の整形 (`promo_core::plan::format_h3_scene_prompt`) を修正する。

1. **ヘッダー分離バグの修正 (`plan.rs`)**
   - `For the target video` で始まる場合、`\n\n` だけでなく最初の `\n` までをヘッダー行として剥がし、後続の空白・改行を `trim()` する。
   - 単一改行 `\n` の直後に `integrated_multimodal_description:` が来ても本文を失わないことを PoC で固定する。
2. **人物なしカットのボイスオーバー表現 (`prompts.rs`)**
   - 画面に人物が映らないカット (ほぼ全ての `product` カットおよび風景・抽象の `mood` カット) では `No person appears on screen, and no visible lips move.` を使うよう指示を改める。
   - 人物が映る `mood` カットに限り `while his/her lips remain completely closed` を使う。
3. **`<d>` タグの逐語保持と `(S1)` 声質統一 (`prompts.rs`)**
   - `<d>[{lang}] ...</d>` の中身は `copy_text` を**一言一句変えず (verbatim)** 入れることを明記する。
   - 話者 `(S1)` の声質 (例: `A calm, clear narrator voice (S1)`) を全シーンで統一するよう指示する。
4. **`overall_soundscape` の `cut_kind` 別分離と BGM の干渉防止 (`prompts.rs` / `plan.rs`)**
   - `product` カット: 控えめな操作音 (キーボード打鍵音・マウスクリック音・静かな作業室の環境音)。
   - `mood` カット: 情景に合った環境音 (または不要なら `N/A`)。`format_h3_scene_prompt` のフォールバック既定値も `CutKind::Product` と `CutKind::Mood` で分ける。
   - `non_diegetic_music`: ナレーションを邪魔しないよう `instrumental only, no vocals, mixed gently under the voiceover` 相当の指示を標準化する。
5. **カットの「終わり方 (Ending State)」の復活 (`prompts.rs`)**
   - `integrated_multimodal_description` の構成を「最初の 1 コマ固定 → カメラ 1 つ (種類・振れ幅・速さ) + 光のダイナミクス → **静かな終わり方 (ending state)**」の 3 段に戻す。

---

### Track 2: FL2VA (First & Last Frame to Video-Audio) ペア出力

隣り合う 2 シーン (`scene[i]` → `scene[i+1]`) の参照画像を始点・終点として MiniMax H3 の FL2VA に貼れるプロンプトを、Rust 純関数で組み立てる。

#### 公式アライメント書式
```text
How the reference pictures align with the target video — Picture 1 (from Shot 1) aligns with the 0.00-second mark of the target video; Picture 2 (from Shot 1) aligns with the {duration:.2}-second mark of the target video.

integrated_multimodal_description: [Shot 1] ...

overall_soundscape: ...

non_diegetic_music: ...
```
- `{duration:.2}` は対象クリップの秒数 (既定は `scene[i].duration_seconds`、範囲 4〜15 秒)。
- `<Picture 1>` = `scene[i].reference_image`、`<Picture 2>` = `scene[i+1].reference_image`。

#### 適合度 (UI 崩れリスクの分類)
異なる UI スクショ同士を FL2VA で繋ぐと文字が溶けるリスクがあるため、純関数 `fl2va_suitability(from, to, promo)` でペアを 3 段階に分類して UI と `scenes.md` に表示する:

| 区分 | 条件 | 扱い |
|---|---|---|
| `Recommended` | `mood` → `product` (導入から製品画面への遷移)、または `product` → `product` で**実効スナップショット番号が同一** (`plate_snapshot_index` 一致) | 推奨バッジ付きで提示 |
| `Caution` | `product` → `product` で**実効スナップショットが異なる**、または `product` → `mood` | 「異なる画面間の遷移は UI 文字が崩れる場合があります」と注記して出力可 |
| `Unavailable` | どちらかの参照画像が未生成 | 無効 (押せない) |

#### 出力先
- **`promo_core`**: `build_fl2va_prompt(from: &Scene, to: &Scene, summary: Option<&AnalyzedSummary>) -> String` (純関数)。
  - `from` の `motion_prompt` から `integrated_multimodal_description` / `overall_soundscape` / `non_diegetic_music` を抽出し、アライメント行を FL2VA 形式に差し替え、終点 `<Picture 2>` への収束文を末尾に添える。
- **GUI (`ScenePanel.vue`)**: 各シーン (最終シーン以外) に「次シーンと繋ぐ (FL2VA)」コピー導線 + 使用画像 2 枚のファイル名表示 + 適合度ラベル。
- **`scenes.md`**: 任意 (末尾に「FL2VA ペア一覧」節を出すか、まずはクリップボード専用にするかは Phase 2 着手時に確定)。

---

### Track 3: 15 秒マルチショット一括 (Ref2VA / タイムスタンプ分割) 実験出力

複数のシーンを **1 本の動画クリップ (最大 15 秒)** にまとめて生成するための実験的エクスポート。

#### チャンク分割ルール (純関数)
- H3 の 1 クリップ上限は **15 秒**・最大参照画像は **9 枚**。
- `ScenePlan.scenes` を先頭から貪欲に束ね、合計秒数が 15 秒を超えない範囲でチャンク (`MultishotChunk`) に分割する (例: 15 秒 = 3 シーン → 1 チャンク、30 秒 = 6 シーン → 2 チャンク)。
- 各チャンク内のショット開始時刻 `t_k` は累積秒数 (`00:00.000`, `00:05.000`, `00:10.000` ...) で算出する。

#### 出力フォーマット (Ref2VA 準拠)
```text
subject_definitions:
  <Picture 1> is the keyframe image for Shot 1 (`scene_01_ref_01.png`, product screen / mood scene).
  <Picture 2> is the keyframe image for Shot 2 (`scene_02_ref_01.png`, ...).
  ...

summary:
  A {chunk_seconds}-second multi-shot promotional video for {app_name} referencing <Picture 1> through <Picture N> sequentially.

retention_analysis:
  <Picture 1> (appears in [Shot 1]): fully_preserved — exact app interface, legible text, and framing are retained.
  <Picture 2> (appears in [Shot 2]): fully_preserved — ...

detailed_description:
  [Shot 1] At 00:00.000, ...
  [Shot 2] At 00:05.000, the camera cuts to ...
  ...

overall_soundscape: ...

non_diegetic_music: ...
```
- **貼り付け手順の明示**: コピー時に「このチャンクで添付する画像一覧 (`scene_01_ref_01.png`, `scene_02_ref_01.png`, ...)」を画面上に並べて表示する (順番が `<Picture 1>`, `<Picture 2>` と一致しないと破綻するため)。
- **実験機能ラベル**: UI 上で「実験機能 (UI 文字が崩れる場合は 1 シーンずつの I2VA を使ってください)」と明示する。

---

## `data_contract.yaml` への影響 (実装前に凍結する名詞)

実装に入る前に以下を `data_contract.yaml` へ追記・凍結する:

1. **`Scene.motion_prompt`** (既存ブロック更新):
   - Track 1 の変更 (人物なしカットのボイスオーバー表現、`<d>` 逐語保持、`(S1)` 統一、`cut_kind` 別 `overall_soundscape`、ending state、ヘッダー単一改行許容、H3 上限 7,000 字)。
2. **`H3Fl2vaTransition`** (新規):
   - `from_scene_id: u32`, `to_scene_id: u32`, `duration_seconds: u32`, `suitability: "recommended | caution | unavailable"`, `prompt: String`。
   - 永続化 (`promo.json`) はしない — `PromoJson` から毎回導出する純関数 (データ重複を作らない)。
3. **`H3MultishotChunk`** (新規):
   - `chunk_index: usize`, `total_seconds: u32`, `scene_ids: Vec<u32>`, `picture_files: Vec<String>`, `prompt: String`。
   - こちらも `promo.json` には保存せず、純関数で毎回導出する。

---

## Phase 計画 (PoC: Red → Green 必須)

| Phase | 内容 | 対象ファイル | PoC (Red → Green) | 状態 |
|---|---|---|---|---|
| **1** | **Track 1: I2VA 公式準拠改善 + ヘッダーバグ修正** | `data_contract.yaml`, `crates/promo_core/src/plan.rs`, `crates/promo_core/src/prompts.rs` | ①ヘッダー直後が単一 `\n` でも本文が消えない ②`product` / `mood` でフォールバック音響が分かれる ③`prompts::scene_prompt` が人物なし表現・逐語保持・ending state・無ボーカル BGM を含む ④既存テスト全通過 + `check_data_contract.py` | **Done (2026-12-13、Red 3 → Green、promo_core 74 / workspace 216 passed・clippy clean)** |
| **2** | **Track 2: FL2VA ペア出力** | `data_contract.yaml`, `crates/promo_core/src/h3.rs`, `app/src-tauri/src/lib.rs`, `app/src/h3.ts`, `app/src/components/ScenePanel.vue`, `app/src/i18n.ts` | ①FL2VA アライメント行 (`0.00-second` / `{S.SS}-second`) と 3 フィールドの整形 ②`fl2va_suitability` の全分岐 (`mood→product`=Recommended, 同 snap=Recommended, 異 snap=Caution, 画像欠損=Unavailable) ③TS/Rust のテスト + i18n 3 言語 + UI 導線 | **Done (2026-12-13、Rust Red 3 + TS Red 1 → Green、workspace 219 / backend 33 / vitest 156・build green・両 clippy clean)** |
| **3** | **Track 3: 15 秒マルチショット (Ref2VA) 実験出力** | `data_contract.yaml`, `crates/promo_core/src/h3.rs`, `app/src-tauri/src/lib.rs`, `app/src/h3.ts`, `app/src/components/ScenePanel.vue`, `app/src/i18n.ts` | ①15 秒チャンク分割 (15s→1 本, 30s→2 本, 単独 10s+8s→分割) ②タイムスタンプ累積 (`00:00.000`, `00:05.000`, ...) ③`subject_definitions` / `retention_analysis` / `detailed_description` と画像順の一致 ④H3 上限 7,000 字の検算 ⑤UI の実験ラベルと添付画像リスト表示 | **Done (2026-12-13、Rust Red 3 → Green、workspace 222 / backend 33 / vitest 157・build green・両 clippy clean)** |
| **4** | **実機比較検証 (MiniMax H3)** | ユーザー手元 (費用発生) | 同一 run で ①I2VA (rev65 vs Phase 1) ②FL2VA (`mood→product` と `product→product`) ③Ref2VA 15 秒一括 の実生成結果を比較し、Track 2/3 の継続・昇格・撤去を判定 | **未着手** |

---

## 確定した判断 (2026-12-13 ユーザー決定)

1. **進め方**: Phase 1 → Phase 2 → Phase 3 の順に **1 Phase ずつ着地**させる。
2. **Track 2 (FL2VA) の UI 置き場**: **案 A** — 各シーンカードのコピー欄に「次と繋ぐ (FL2VA)」ボタンを並べる。
3. **Track 3 (15 秒マルチショット) の書式**: **案 A (Ref2VA 形式)** — `subject_definitions` + `retention_analysis` + `detailed_description` で各ショットの参照画像を添付する。

---

## 接地の限界

- MiniMax H3 での動画生成品質は、この環境からは検証できない (API 直接連携はスコープ外であり、生成には費用がかかる)。
- **Track 2 (FL2VA) の異なる UI スクショ間遷移**と **Track 3 (Ref2VA) での UI 文字保持率**は、公式仕様の記述に基づく仮説であり、実機で UI が崩れる場合は Phase 4 で仕様を絞る (例: FL2VA を `mood→product` 専用にする、Ref2VA を撤去する等) 前提で進める。
- `format_h3_scene_prompt` が LLM 出力の崩れた構造をどこまで救済できるかは、実 run の出力パターンに依存する (まずは単一改行バグを確実に塞ぐ)。
