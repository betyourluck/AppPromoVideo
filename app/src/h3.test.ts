import { describe, expect, it } from "vitest";
import { fl2vaSuitability, formatPictureOrder, sceneRangeLabel } from "./h3";

const s = (
  scene_id: number,
  cut_kind: "product" | "mood",
  snapshot_index: number | null,
  reference_image: string | null,
) => ({ scene_id, cut_kind, snapshot_index, reference_image });

describe("fl2vaSuitability (promo_core::h3::fl2va_suitability と対の 6 ケース)", () => {
  it("covers all six cases and respects plate_overrides", () => {
    const mNoImg = s(1, "mood", null, null);
    const mOk = s(1, "mood", null, "scene_01_ref_01.png");
    const m2Ok = s(2, "mood", null, "scene_02_ref_01.png");
    const p0 = s(2, "product", 0, "scene_02_ref_01.png");
    const p0b = s(3, "product", 0, "scene_03_ref_01.png");
    const p1 = s(3, "product", 1, "scene_03_ref_01.png");

    // 1. 参照画像なし -> unavailable
    expect(fl2vaSuitability(mNoImg, p0)).toBe("unavailable");
    expect(fl2vaSuitability(mOk, mNoImg)).toBe("unavailable");
    // 2. mood -> product -> recommended
    expect(fl2vaSuitability(mOk, p0)).toBe("recommended");
    // 3. mood -> mood -> recommended
    expect(fl2vaSuitability(mOk, m2Ok)).toBe("recommended");
    // 4. product(snap 0) -> product(snap 0) -> recommended
    expect(fl2vaSuitability(p0, p0b)).toBe("recommended");
    // 5. product(snap 0) -> product(snap 1) -> caution
    expect(fl2vaSuitability(p0, p1)).toBe("caution");
    // 6. product -> mood -> caution
    expect(fl2vaSuitability(p0, m2Ok)).toBe("caution");

    // plate_overrides で scene 3 を snap 0 に選び直したら同一画面なので recommended
    expect(fl2vaSuitability(p0, p1, { 3: { snapshot_index: 0 } })).toBe("recommended");
  });
});

describe("multishot display helpers (spec 02 Phase 3)", () => {
  it("formats picture order and scene range labels", () => {
    expect(formatPictureOrder(["scene_01_ref_01.png", "scene_02_ref_01.png"])).toBe(
      "<Picture 1> scene_01_ref_01.png · <Picture 2> scene_02_ref_01.png",
    );
    expect(sceneRangeLabel([1, 2, 3])).toBe("#1–#3");
    expect(sceneRangeLabel([4])).toBe("#4");
    expect(sceneRangeLabel([])).toBe("-");
  });
});
