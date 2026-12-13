//! MiniMax H3 拡張出力 (spec 02: FL2VA / Ref2VA マルチショット)。
//!
//! `promo.json` には保存せず、既存の `PromoJson` から純関数で毎回導出する。

use serde::{Deserialize, Serialize};

use crate::export::{PromoJson, plate_snapshot_index};
use crate::plan::{AnalyzedSummary, CutKind, Scene, parse_h3_sections};

const FL2VA_MIN_SECS: u32 = 4;
const FL2VA_MAX_SECS: u32 = 15;
const MULTISHOT_MAX_SECS: u32 = 15;
const MULTISHOT_MAX_PICTURES: usize = 9;
/// MiniMax H3 のプロンプト文字数上限 (契約 `H3MultishotChunk.limits.prompt_char_limit`)。
pub const H3_PROMPT_CHAR_LIMIT: usize = 7000;
const FL2VA_END_NOTE: &str = "The shot transitions smoothly from the opening frame of <Picture 1> and settles cleanly into the exact composition of <Picture 2> by the end of the clip.";

/// FL2VA (始点 + 終点の 2 枚指定) の適合度 (契約 `H3Fl2vaTransition.suitability`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fl2vaSuitability {
    /// 推奨: mood → product の導入、mood → mood、または同一スナップショット間の遷移。
    Recommended,
    /// 注意: 異なるスナップショット間の遷移や product → mood (UI 文字が崩れる恐れ)。
    Caution,
    /// 不可: 始点または終点の参照画像が未生成。
    Unavailable,
}

/// 隣り合う 2 シーンを FL2VA で繋ぐ出力 (契約 `H3Fl2vaTransition`)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct H3Fl2vaTransition {
    pub from_scene_id: u32,
    pub to_scene_id: u32,
    pub from_image: Option<String>,
    pub to_image: Option<String>,
    pub duration_seconds: u32,
    pub suitability: Fl2vaSuitability,
    pub prompt: String,
}

fn has_reference_image(scene: &Scene) -> bool {
    scene.reference_image.as_deref().is_some_and(|s| !s.trim().is_empty())
}

/// 2 シーン間の FL2VA 適合度を判定する (契約 `H3Fl2vaTransition.suitability_rules`)。
///
/// TS 側 (`app/src/h3.ts`) にも同じ規則の純関数があり、対の 6 ケースで食い違いを見張る。
pub fn fl2va_suitability(from: &Scene, to: &Scene, promo: &PromoJson) -> Fl2vaSuitability {
    if !has_reference_image(from) || !has_reference_image(to) {
        return Fl2vaSuitability::Unavailable;
    }
    let from_snap = plate_snapshot_index(from, promo.plate_overrides.get(&from.scene_id));
    let to_snap = plate_snapshot_index(to, promo.plate_overrides.get(&to.scene_id));
    match (from_snap, to_snap) {
        // 面なし -> 面あり (導入) / 面なし -> 面なし
        (None, _) => Fl2vaSuitability::Recommended,
        // 同一スナップショット間の遷移
        (Some(a), Some(b)) if a == b => Fl2vaSuitability::Recommended,
        // 異なるスナップショット間、または面あり -> 面なし
        _ => Fl2vaSuitability::Caution,
    }
}

/// 2 シーンの FL2VA プロンプトを組み立てる (唯一の正本)。
pub fn build_fl2va_prompt(from: &Scene, _to: &Scene, summary: Option<&AnalyzedSummary>) -> String {
    let secs = from.duration_seconds.clamp(FL2VA_MIN_SECS, FL2VA_MAX_SECS);
    let header = format!(
        "How the reference pictures align with the target video — \
         Picture 1 (from Shot 1) aligns with the 0.00-second mark of the target video; \
         Picture 2 (from Shot 1) aligns with the {secs}.00-second mark of the target video."
    );
    let s = parse_h3_sections(&from.motion_prompt, from.cut_kind, summary);
    let desc = if s.description.contains("<Picture 2>") {
        s.description
    } else if s.description.is_empty() {
        FL2VA_END_NOTE.to_string()
    } else {
        format!("{} {FL2VA_END_NOTE}", s.description)
    };
    format!(
        "{header}\n\nintegrated_multimodal_description: [Shot 1] {desc}\n\noverall_soundscape: {}\n\nnon_diegetic_music: {}",
        s.soundscape, s.music
    )
}

/// `from_scene_id` と直後のシーンから `H3Fl2vaTransition` を導出する。最終シーンや不在 ID は `None`。
pub fn build_fl2va_transition(promo: &PromoJson, from_scene_id: u32) -> Option<H3Fl2vaTransition> {
    let idx = promo.plan.scenes.iter().position(|s| s.scene_id == from_scene_id)?;
    let from = &promo.plan.scenes[idx];
    let to = promo.plan.scenes.get(idx + 1)?;
    let suitability = fl2va_suitability(from, to, promo);
    let duration_seconds = from.duration_seconds.clamp(FL2VA_MIN_SECS, FL2VA_MAX_SECS);
    let prompt = build_fl2va_prompt(from, to, Some(&promo.summary));
    Some(H3Fl2vaTransition {
        from_scene_id: from.scene_id,
        to_scene_id: to.scene_id,
        from_image: from.reference_image.clone(),
        to_image: to.reference_image.clone(),
        duration_seconds,
        suitability,
        prompt,
    })
}

/// 複数シーンを最大 15 秒の 1 クリップに束ねる Ref2VA 実験出力 (契約 `H3MultishotChunk`)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct H3MultishotChunk {
    pub chunk_index: usize,
    pub total_seconds: u32,
    pub scene_ids: Vec<u32>,
    pub picture_files: Vec<String>,
    pub missing_scene_ids: Vec<u32>,
    pub prompt: String,
    pub char_count: usize,
    pub exceeds_h3_limit: bool,
}

/// `PromoJson` の全シーンを 15 秒・9 枚上限でチャンク分割し、Ref2VA プロンプトを組み立てる (唯一の正本)。
pub fn build_multishot_chunks(promo: &PromoJson) -> Vec<H3MultishotChunk> {
    if promo.plan.scenes.is_empty() {
        return Vec::new();
    }

    let mut groups: Vec<Vec<&Scene>> = Vec::new();
    let mut current: Vec<&Scene> = Vec::new();
    let mut current_secs: u32 = 0;

    for sc in &promo.plan.scenes {
        let would_exceed_secs = !current.is_empty() && current_secs.saturating_add(sc.duration_seconds) > MULTISHOT_MAX_SECS;
        let would_exceed_pics = current.len() >= MULTISHOT_MAX_PICTURES;
        if would_exceed_secs || would_exceed_pics {
            groups.push(std::mem::take(&mut current));
            current_secs = 0;
        }
        current_secs = current_secs.saturating_add(sc.duration_seconds);
        current.push(sc);
    }
    if !current.is_empty() {
        groups.push(current);
    }

    groups
        .into_iter()
        .enumerate()
        .map(|(idx, group)| compile_ref2va_chunk(idx + 1, &group, &promo.summary))
        .collect()
}

fn compile_ref2va_chunk(chunk_index: usize, group: &[&Scene], summary: &AnalyzedSummary) -> H3MultishotChunk {
    let total_seconds: u32 = group.iter().map(|s| s.duration_seconds).sum();
    let scene_ids: Vec<u32> = group.iter().map(|s| s.scene_id).collect();
    let mut picture_files = Vec::new();
    let mut missing_scene_ids = Vec::new();

    let mut subj_lines = Vec::new();
    let mut ret_lines = Vec::new();
    let mut desc_lines = Vec::new();
    let mut soundscapes: Vec<String> = Vec::new();
    let mut music_choice: Option<String> = None;

    let mut elapsed: u32 = 0;
    for (i, sc) in group.iter().enumerate() {
        let pic_num = i + 1;
        match sc.reference_image.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(file) => picture_files.push(file.to_string()),
            None => missing_scene_ids.push(sc.scene_id),
        }

        let kind_desc = match sc.cut_kind {
            CutKind::Product => "real product UI screen",
            CutKind::Mood => "atmospheric mood scene",
        };
        subj_lines.push(format!("  <Picture {pic_num}> is the keyframe image for Shot {pic_num} ({kind_desc})."));

        let ret_detail = match sc.cut_kind {
            CutKind::Product => "exact app interface, legible text, and framing are retained.",
            CutKind::Mood => "visual atmosphere, lighting, and composition are retained.",
        };
        ret_lines.push(format!("  <Picture {pic_num}> (appears in [Shot {pic_num}]): fully_preserved — {ret_detail}"));

        let sec = parse_h3_sections(&sc.motion_prompt, sc.cut_kind, Some(summary));
        let desc = sec.description.replace("<Picture 1>", &format!("<Picture {pic_num}>"));
        let ts = format!("{:02}:{:02}.000", elapsed / 60, elapsed % 60);
        if pic_num == 1 {
            desc_lines.push(format!("  [Shot 1] At {ts}, {desc}"));
        } else {
            desc_lines.push(format!("  [Shot {pic_num}] At {ts}, the camera cuts to <Picture {pic_num}>. {desc}"));
        }
        elapsed = elapsed.saturating_add(sc.duration_seconds);

        let sp = sec.soundscape.trim();
        if !sp.is_empty() && !sp.eq_ignore_ascii_case("N/A") && !soundscapes.iter().any(|x| x == sp) {
            soundscapes.push(sp.to_string());
        }
        if music_choice.is_none() {
            let m = sec.music.trim();
            if !m.is_empty() && !m.eq_ignore_ascii_case("N/A") {
                music_choice = Some(m.to_string());
            }
        }
    }

    let app_name = summary.app_name.trim();
    let app_label = if app_name.is_empty() { "the application" } else { app_name };
    let summary_line = if group.len() == 1 {
        format!("  A {total_seconds}-second promotional video for {app_label} referencing <Picture 1>.")
    } else {
        format!(
            "  A {total_seconds}-second multi-shot promotional video for {app_label} referencing <Picture 1> through <Picture {}> sequentially.",
            group.len()
        )
    };

    let overall_soundscape = if soundscapes.is_empty() {
        "N/A".to_string()
    } else {
        soundscapes.join(" ")
    };
    let non_diegetic_music = music_choice.unwrap_or_else(|| "N/A".to_string());

    let prompt = format!(
        "subject_definitions:\n{}\n\nsummary:\n{}\n\nretention_analysis:\n{}\n\ndetailed_description:\n{}\n\noverall_soundscape: {}\n\nnon_diegetic_music: {}",
        subj_lines.join("\n"),
        summary_line,
        ret_lines.join("\n"),
        desc_lines.join("\n"),
        overall_soundscape,
        non_diegetic_music,
    );
    let char_count = prompt.chars().count();
    let exceeds_h3_limit = char_count > H3_PROMPT_CHAR_LIMIT;

    H3MultishotChunk {
        chunk_index,
        total_seconds,
        scene_ids,
        picture_files,
        missing_scene_ids,
        prompt,
        char_count,
        exceeds_h3_limit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::PlateOverride;
    use crate::plan::{Aspect, CutKind, H3_I2VA_HEADER, ScenePlan, VisualIdentity};

    fn scene(id: u32, kind: CutKind, snap: Option<u32>, img: Option<&str>) -> Scene {
        Scene {
            scene_id: id,
            cut_kind: kind,
            snapshot_index: snap,
            plate_tilt: None,
            motion_prompt: format!(
                "{H3_I2VA_HEADER}\n\n\
                 integrated_multimodal_description: [Shot 1] The camera pushes in with small amplitude at slow speed.\n\n\
                 overall_soundscape: Crisp keyboard clicks.\n\n\
                 non_diegetic_music: Subtle instrumental synth pads (no vocals)."
            ),
            duration_seconds: 5,
            shot_type: "Medium".into(),
            video_prompt: "Fallback video prompt.".into(),
            copy_text: "コピー文".into(),
            image_prompt: "Clean studio backdrop.".into(),
            reference_image: img.map(str::to_string),
        }
    }

    fn promo_with(scenes: Vec<Scene>) -> PromoJson {
        PromoJson {
            project_path: "D:/repo".into(),
            snapshot_paths: vec!["a.png".into(), "b.png".into()],
            video_concept: "minimal".into(),
            summary: AnalyzedSummary {
                app_name: "Demo".into(),
                one_liner: "One".into(),
                core_value: "Core".into(),
                target_audience: "Devs".into(),
                differentiators: vec![],
                hook_copy: "Hook".into(),
                visual_identity: VisualIdentity {
                    palette: vec![],
                    mood: "calm, minimal".into(),
                    ui_traits: vec![],
                },
            },
            plan: ScenePlan {
                total_seconds: 15,
                aspect: Aspect::Landscape,
                scenes,
            },
            caption_overrides: Default::default(),
            plate_overrides: Default::default(),
            original_copy: Default::default(),
            plate_mode: Default::default(),
            run_stats: None,
        }
    }

    #[test]
    fn fl2va_suitability_covers_all_six_cases_and_plate_overrides() {
        let m_no_img = scene(1, CutKind::Mood, None, None);
        let m_ok = scene(1, CutKind::Mood, None, Some("scene_01_ref_01.png"));
        let m2_ok = scene(2, CutKind::Mood, None, Some("scene_02_ref_01.png"));
        let p0 = scene(2, CutKind::Product, Some(0), Some("scene_02_ref_01.png"));
        let p0_b = scene(3, CutKind::Product, Some(0), Some("scene_03_ref_01.png"));
        let p1 = scene(3, CutKind::Product, Some(1), Some("scene_03_ref_01.png"));

        let mut pr = promo_with(vec![m_ok.clone(), p0.clone(), p1.clone()]);

        // 1. 参照画像なし -> Unavailable
        assert_eq!(fl2va_suitability(&m_no_img, &p0, &pr), Fl2vaSuitability::Unavailable);
        assert_eq!(fl2va_suitability(&m_ok, &m_no_img, &pr), Fl2vaSuitability::Unavailable);
        // 2. mood -> product -> Recommended
        assert_eq!(fl2va_suitability(&m_ok, &p0, &pr), Fl2vaSuitability::Recommended);
        // 3. mood -> mood -> Recommended
        assert_eq!(fl2va_suitability(&m_ok, &m2_ok, &pr), Fl2vaSuitability::Recommended);
        // 4. product(snap 0) -> product(snap 0) -> Recommended
        assert_eq!(fl2va_suitability(&p0, &p0_b, &pr), Fl2vaSuitability::Recommended);
        // 5. product(snap 0) -> product(snap 1) -> Caution
        assert_eq!(fl2va_suitability(&p0, &p1, &pr), Fl2vaSuitability::Caution);
        // 6. product -> mood -> Caution
        assert_eq!(fl2va_suitability(&p0, &m2_ok, &pr), Fl2vaSuitability::Caution);

        // plate_overrides で scene 3 を snap 0 に選び直したら同一画面なので Recommended になる。
        pr.plate_overrides.insert(3, PlateOverride { snapshot_index: Some(0), ..Default::default() });
        assert_eq!(fl2va_suitability(&p0, &p1, &pr), Fl2vaSuitability::Recommended);
    }

    #[test]
    fn build_fl2va_prompt_formats_alignment_header_and_three_fields() {
        let from = scene(1, CutKind::Mood, None, Some("scene_01_ref_01.png"));
        let to = scene(2, CutKind::Product, Some(0), Some("scene_02_ref_01.png"));
        let out = build_fl2va_prompt(&from, &to, None);

        assert!(
            out.starts_with(
                "How the reference pictures align with the target video — \
                 Picture 1 (from Shot 1) aligns with the 0.00-second mark of the target video; \
                 Picture 2 (from Shot 1) aligns with the 5.00-second mark of the target video.\n\n\
                 integrated_multimodal_description: [Shot 1]"
            ),
            "{out}"
        );
        assert!(!out.contains(H3_I2VA_HEADER), "旧 I2VA ヘッダーが残っている: {out}");
        assert!(out.contains("The camera pushes in with small amplitude at slow speed."), "{out}");
        assert!(out.contains("<Picture 2>"), "終点フレームへの収束記述が無い: {out}");
        assert!(out.contains("overall_soundscape: Crisp keyboard clicks."), "{out}");
        assert!(out.contains("non_diegetic_music: Subtle instrumental synth pads (no vocals)."), "{out}");

        // 尺のクランプ (4..=15) と素の文の補完
        let mut plain = scene(1, CutKind::Mood, None, Some("scene_01_ref_01.png"));
        plain.duration_seconds = 20;
        plain.motion_prompt = "Gentle drift forward.".into();
        let clamped = build_fl2va_prompt(&plain, &to, None);
        assert!(clamped.contains("15.00-second mark"), "{clamped}");
        assert!(clamped.contains("overall_soundscape:") && clamped.contains("non_diegetic_music:"), "{clamped}");
    }

    #[test]
    fn build_fl2va_transition_returns_pair_or_none_at_end() {
        let s1 = scene(1, CutKind::Mood, None, Some("scene_01_ref_01.png"));
        let s2 = scene(2, CutKind::Product, Some(0), Some("scene_02_ref_01.png"));
        let pr = promo_with(vec![s1, s2]);

        let tr = build_fl2va_transition(&pr, 1).expect("scene 1 -> 2 のペアが返る");
        assert_eq!(tr.from_scene_id, 1);
        assert_eq!(tr.to_scene_id, 2);
        assert_eq!(tr.from_image.as_deref(), Some("scene_01_ref_01.png"));
        assert_eq!(tr.to_image.as_deref(), Some("scene_02_ref_01.png"));
        assert_eq!(tr.duration_seconds, 5);
        assert_eq!(tr.suitability, Fl2vaSuitability::Recommended);
        assert!(tr.prompt.contains("Picture 2 (from Shot 1)"));

        assert_eq!(build_fl2va_transition(&pr, 2), None, "最終シーンは None");
        assert_eq!(build_fl2va_transition(&pr, 99), None, "存在しない ID は None");
    }

    #[test]
    fn multishot_chunks_split_by_15s_and_accumulate_timestamps() {
        // 15 秒 (5s x 3) -> 1 チャンク
        let pr15 = promo_with(vec![
            scene(1, CutKind::Mood, None, Some("scene_01_ref_01.png")),
            scene(2, CutKind::Product, Some(0), Some("scene_02_ref_01.png")),
            scene(3, CutKind::Product, Some(1), Some("scene_03_ref_01.png")),
        ]);
        let chunks15 = build_multishot_chunks(&pr15);
        assert_eq!(chunks15.len(), 1);
        assert_eq!(chunks15[0].chunk_index, 1);
        assert_eq!(chunks15[0].total_seconds, 15);
        assert_eq!(chunks15[0].scene_ids, vec![1, 2, 3]);
        assert!(chunks15[0].prompt.contains("[Shot 1] At 00:00.000,"), "{}", chunks15[0].prompt);
        assert!(chunks15[0].prompt.contains("[Shot 2] At 00:05.000, the camera cuts to"), "{}", chunks15[0].prompt);
        assert!(chunks15[0].prompt.contains("[Shot 3] At 00:10.000, the camera cuts to"), "{}", chunks15[0].prompt);

        // 30 秒 (5s x 6) -> 2 チャンク
        let scenes30: Vec<Scene> = (1..=6)
            .map(|id| scene(id, CutKind::Product, Some(0), Some(&format!("scene_{id:02}_ref_01.png"))))
            .collect();
        let chunks30 = build_multishot_chunks(&promo_with(scenes30));
        assert_eq!(chunks30.len(), 2);
        assert_eq!(chunks30[0].scene_ids, vec![1, 2, 3]);
        assert_eq!(chunks30[1].scene_ids, vec![4, 5, 6]);
        assert_eq!(chunks30[1].chunk_index, 2);
        assert!(chunks30[1].prompt.contains("[Shot 1] At 00:00.000,"), "2 チャンク目も 0 秒から");

        // 10s + 8s = 18s -> 15s 超なので 2 チャンクに分割
        let mut a = scene(1, CutKind::Mood, None, Some("scene_01_ref_01.png"));
        a.duration_seconds = 10;
        let mut b = scene(2, CutKind::Product, Some(0), Some("scene_02_ref_01.png"));
        b.duration_seconds = 8;
        let chunks_split = build_multishot_chunks(&promo_with(vec![a, b]));
        assert_eq!(chunks_split.len(), 2);
        assert_eq!(chunks_split[0].total_seconds, 10);
        assert_eq!(chunks_split[1].total_seconds, 8);
    }

    #[test]
    fn multishot_ref2va_prompt_maps_pictures_and_checks_char_limit() {
        let mut s1 = scene(1, CutKind::Mood, None, Some("scene_01_ref_01.png"));
        s1.motion_prompt = format!(
            "{H3_I2VA_HEADER}\n\nintegrated_multimodal_description: [Shot 1] Anchored to <Picture 1>, soft light rises.\n\noverall_soundscape: Soft wind.\n\nnon_diegetic_music: Calm instrumental synth (no vocals)."
        );
        let mut s2 = scene(2, CutKind::Product, Some(0), Some("scene_02_ref_01.png"));
        s2.motion_prompt = format!(
            "{H3_I2VA_HEADER}\n\nintegrated_multimodal_description: [Shot 1] Starting from <Picture 1>, subtle gleam sweeps the screen.\n\noverall_soundscape: Crisp clicks.\n\nnon_diegetic_music: Calm instrumental synth (no vocals)."
        );
        let chunks = build_multishot_chunks(&promo_with(vec![s1, s2.clone()]));
        assert_eq!(chunks.len(), 1);
        let c = &chunks[0];
        assert_eq!(c.picture_files, vec!["scene_01_ref_01.png", "scene_02_ref_01.png"]);
        assert!(c.missing_scene_ids.is_empty());
        for section in [
            "subject_definitions:",
            "summary:",
            "retention_analysis:",
            "detailed_description:",
            "overall_soundscape:",
            "non_diegetic_music:",
        ] {
            assert!(c.prompt.contains(section), "{section} が無い:\n{}", c.prompt);
        }
        assert!(c.prompt.contains("Starting from <Picture 2>"), "Shot 2 の <Picture 1> が <Picture 2> に書き換わる:\n{}", c.prompt);
        assert_eq!(c.char_count, c.prompt.chars().count());
        assert!(!c.exceeds_h3_limit);

        // 7,000 字を超える場合は exceeds_h3_limit が立つ
        let mut huge = s2;
        huge.motion_prompt = "a".repeat(H3_PROMPT_CHAR_LIMIT + 100);
        let huge_chunks = build_multishot_chunks(&promo_with(vec![huge]));
        assert!(huge_chunks[0].exceeds_h3_limit);
    }

    #[test]
    fn multishot_chunks_report_missing_reference_images() {
        let pr = promo_with(vec![
            scene(1, CutKind::Mood, None, Some("scene_01_ref_01.png")),
            scene(2, CutKind::Product, Some(0), None),
        ]);
        let chunks = build_multishot_chunks(&pr);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].missing_scene_ids, vec![2]);
    }
}
