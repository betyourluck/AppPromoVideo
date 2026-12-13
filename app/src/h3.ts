/**
 * MiniMax H3 拡張出力のフロントエンド補助 (spec 02 Phase 2)。
 *
 * FL2VA の適合度判定 (`fl2vaSuitability`) は `promo_core::h3::fl2va_suitability` と同じ規則を持ち、
 * 対の 6 ケースで食い違いを見張る (`h3.test.ts` / `crates/promo_core/src/h3.rs`)。
 * プロンプト文字列の組み立て自体は Rust (Tauri command `build_fl2va_transition`) が唯一の正本。
 */
import { plateSnapshotIndex } from "./plate";
import type { PlateOverride, Scene } from "./types";

export type Fl2vaSuitability = "recommended" | "caution" | "unavailable";

export interface H3Fl2vaTransition {
  from_scene_id: number;
  to_scene_id: number;
  from_image: string | null;
  to_image: string | null;
  duration_seconds: number;
  suitability: Fl2vaSuitability;
  prompt: string;
}

export interface H3MultishotChunk {
  chunk_index: number;
  total_seconds: number;
  scene_ids: number[];
  picture_files: string[];
  missing_scene_ids: number[];
  prompt: string;
  char_count: number;
  exceeds_h3_limit: boolean;
}

/** 添付画像の順番 (`<Picture 1>`, `<Picture 2>`, ...) を 1 行で示す (spec 02 Phase 3)。 */
export function formatPictureOrder(files: string[]): string {
  return files.map((f, i) => `<Picture ${i + 1}> ${f}`).join(" · ");
}

/** チャンクに含まれるシーン番号の範囲表記 (`#1–#3` / `#4`)。 */
export function sceneRangeLabel(sceneIds: number[]): string {
  if (sceneIds.length === 0) return "-";
  if (sceneIds.length === 1) return `#${sceneIds[0]}`;
  return `#${sceneIds[0]}–#${sceneIds[sceneIds.length - 1]}`;
}

function hasImage(scene: Pick<Scene, "reference_image">): boolean {
  return typeof scene.reference_image === "string" && scene.reference_image.trim().length > 0;
}

export function fl2vaSuitability(
  from: Pick<Scene, "scene_id" | "cut_kind" | "snapshot_index" | "reference_image">,
  to: Pick<Scene, "scene_id" | "cut_kind" | "snapshot_index" | "reference_image">,
  plateOverrides?: Record<number, PlateOverride>,
): Fl2vaSuitability {
  if (!hasImage(from) || !hasImage(to)) return "unavailable";
  const fromSnap = plateSnapshotIndex(from, plateOverrides?.[from.scene_id]);
  const toSnap = plateSnapshotIndex(to, plateOverrides?.[to.scene_id]);
  if (fromSnap === null) return "recommended";
  if (toSnap !== null && fromSnap === toSnap) return "recommended";
  return "caution";
}
