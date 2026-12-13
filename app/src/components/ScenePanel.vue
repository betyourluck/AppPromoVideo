<script setup lang="ts">
/**
 * 中央ペイン: 要約 / シーン表 / 参照画像。コピーはプロバイダ別 (契約 ExportPackage.clipboard):
 * MiniMax (画像→動画) は motion_prompt のみ、汎用は別行にメタ。`--ar` はどこにも出さない。
 */
import { computed, onUnmounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { useStore } from "../store";
import { runHeaderStats } from "../runs";
import { currentPhase, elapsedLabel, phaseSteps } from "../runPhase";
import { snapshotChipLabel } from "../plate";
import {
  fl2vaSuitability,
  formatPictureOrder,
  sceneRangeLabel,
  type Fl2vaSuitability,
  type H3Fl2vaTransition,
  type H3MultishotChunk,
} from "../h3";
import type { Scene, SceneOp } from "../types";
import { t } from "../i18n";
import Lightbox from "./Lightbox.vue";
import CaptionEditor from "./CaptionEditor.vue";
import Icon from "./Icon.vue";
import Rich from "./Rich.vue";
import { ask } from "../dialog";

const store = useStore();
type Target = "minimax" | "generic";
const target = ref<Target>("minimax");
const copiedSceneId = ref<number | null>(null);
const copiedFl2vaId = ref<number | null>(null);
const multishotOpen = ref(false);
const multishotChunks = ref<H3MultishotChunk[]>([]);
const copiedChunkIdx = ref<number | null>(null);

const promo = computed(() => store.result?.promo ?? null);

/**
 * 実行中ブロック (rev49、ユーザー「実行中は画面が固まっているように見える」)。
 * 段は進捗ログの stage から (`runPhase.ts`)、経過時間は running が立った時刻から 1 秒刻み。
 * 経過時間は**アニメーションを切った環境 (prefers-reduced-motion) でも動いていることが分かる**ための表示。
 */
const phaseKey = { brief: "scene.phaseBrief", analyze: "scene.phaseAnalyze", plan: "scene.phasePlan", images: "scene.phaseImages" } as const;
const steps = computed(() => phaseSteps(currentPhase(store.log), store.image.enabled));
const startTs = ref(Date.now());
const now = ref(Date.now());
let ticker: number | undefined;
watch(
  () => store.running,
  (running) => {
    if (running) {
      startTs.value = Date.now();
      now.value = startTs.value;
      ticker = window.setInterval(() => (now.value = Date.now()), 1000);
    } else if (ticker !== undefined) {
      window.clearInterval(ticker);
      ticker = undefined;
    }
  },
  { immediate: true },
);
onUnmounted(() => {
  if (ticker !== undefined) window.clearInterval(ticker);
});
const elapsed = computed(() => elapsedLabel(startTs.value, now.value));
const lastText = computed(() => {
  const last = store.log[store.log.length - 1];
  if (!last || last.stage === "error") return "";
  return last.text.length > 120 ? last.text.slice(0, 120) + "…" : last.text;
});

/**
 * プロンプトの編集モード (rev37、ユーザー「鉛筆を押してシーンの編集モードにしてから書き換えたい」)。
 * **常に書き換えられる欄にしない** — 読むつもりの操作で壊れるため。入れるのは 1 シーンずつ。
 * 保存は backend (promo.json と scenes.md を書き直す)。破棄は入る前の値に戻すだけ。
 */
const editingSceneId = ref<number | null>(null);
const draft = ref({ motion: "", video: "" });
const savingPrompts = ref(false);
const busyScene = ref(false);

const scenes = computed(() => promo.value?.plan.scenes ?? []);

/** 尺の合計と `total_seconds` のずれ (秒)。**直さない、出すだけ** (契約 `SceneEdit.duration`)。 */
const durationDrift = computed(() => {
  const p = promo.value;
  if (!p) return 0;
  return scenes.value.reduce((n, s) => n + s.duration_seconds, 0) - p.plan.total_seconds;
});

/** 並び替え / 複製 / 削除 (rev43)。**backend が返した promo に差し替わる** — 手元で並べ替えない。 */
async function edit(op: SceneOp, sceneId: number) {
  busyScene.value = true;
  try {
    await store.editScenes(op, sceneId);
  } finally {
    busyScene.value = false;
  }
}

/** 削除は取り消せない (参照画像も消える) ので確認する。ブラウザ標準は使わない (rev26)。 */
async function askRemove(sceneId: number) {
  // 取り返しがつかない (参照画像も消える) ので danger。
  const ok = await ask({
    title: t("scene.removeTitle"),
    message: t("scene.removeMessage", { id: sceneId }),
    ok: t("scene.remove"),
    danger: true,
  });
  if (ok) await edit("remove", sceneId);
}

function startEdit(s: Scene) {
  editingSceneId.value = s.scene_id;
  draft.value = { motion: s.motion_prompt, video: s.video_prompt };
}

async function savePrompts(sceneId: number) {
  savingPrompts.value = true;
  try {
    if (await store.updateScenePrompts(sceneId, draft.value.motion, draft.value.video)) editingSceneId.value = null;
  } finally {
    savingPrompts.value = false;
  }
}

/** MiniMax (画像→動画) は画像 + 動きの短文。汎用 t2v は全文 + 別行のメタ (Veo / Sora は指示に従わないので外した)。 */
function clipboardText(s: Scene): string {
  if (target.value === "minimax") return (s.motion_prompt || s.video_prompt).trim();
  const prompt = s.video_prompt.trim();
  return promo.value ? `${prompt}\n[aspect ${promo.value.plan.aspect} | ${s.duration_seconds}s]` : prompt;
}

async function copy(text: string, msg: string) {
  try {
    await navigator.clipboard.writeText(text);
    store.showToast(msg);
  } catch (e) {
    store.push("error", t("scene.clipboardFailed", { error: String(e) }));
  }
}

function copyAll() {
  if (!promo.value) return;
  const all = promo.value.plan.scenes.map((s) => `# Scene ${s.scene_id} (${s.duration_seconds}s)\n${clipboardText(s)}`).join("\n\n");
  copy(all, t("scene.toastCopyAll"));
}

async function copyScene(s: Scene) {
  await copy(clipboardText(s), t("scene.toastCopyScene", { id: s.scene_id }));
  copiedSceneId.value = s.scene_id;
  setTimeout(() => {
    if (copiedSceneId.value === s.scene_id) {
      copiedSceneId.value = null;
    }
  }, 1600);
}

/** spec 02 Phase 2: 隣り合う 2 シーンの FL2VA 適合度。プロンプト本文は Rust (`build_fl2va_transition`) が正本。 */
function pairSuitability(i: number): Fl2vaSuitability {
  const from = scenes.value[i];
  const to = scenes.value[i + 1];
  if (!from || !to) return "unavailable";
  return fl2vaSuitability(from, to, promo.value?.plate_overrides);
}

async function copyFl2va(s: Scene) {
  if (!promo.value) return;
  try {
    const tr = await invoke<H3Fl2vaTransition | null>("build_fl2va_transition", {
      promo: promo.value,
      fromSceneId: s.scene_id,
    });
    if (!tr) return;
    await copy(
      tr.prompt,
      t("scene.toastCopyFl2va", {
        from: tr.from_scene_id,
        to: tr.to_scene_id,
        img1: tr.from_image ?? "-",
        img2: tr.to_image ?? "-",
      }),
    );
    copiedFl2vaId.value = s.scene_id;
    setTimeout(() => {
      if (copiedFl2vaId.value === s.scene_id) {
        copiedFl2vaId.value = null;
      }
    }, 1600);
  } catch (e) {
    store.push("error", String(e));
  }
}

/** spec 02 Phase 3: 15 秒マルチショット (Ref2VA・実験機能)。開いている時だけ Rust 正本から導出する。 */
async function refreshMultishot() {
  if (!promo.value) {
    multishotChunks.value = [];
    return;
  }
  try {
    multishotChunks.value = await invoke<H3MultishotChunk[]>("build_multishot_chunks", { promo: promo.value });
  } catch (e) {
    store.push("error", String(e));
  }
}

function onMultishotToggle(ev: Event) {
  const open = (ev.target as HTMLDetailsElement).open;
  multishotOpen.value = open;
  if (open) void refreshMultishot();
}

watch(promo, () => {
  if (multishotOpen.value) void refreshMultishot();
});

async function copyMultishot(c: H3MultishotChunk) {
  await copy(c.prompt, t("scene.toastCopyMultishot", { n: c.chunk_index, count: c.picture_files.length }));
  copiedChunkIdx.value = c.chunk_index;
  setTimeout(() => {
    if (copiedChunkIdx.value === c.chunk_index) {
      copiedChunkIdx.value = null;
    }
  }, 1600);
}

async function openPackage() {
  if (!store.result) return;
  try {
    await invoke("open_folder", { path: store.result.package_dir });
  } catch (e) {
    store.push("error", String(e));
  }
}

async function copyPackage() {
  if (!store.result) return;
  const dst = await invoke<string | null>("pick_directory");
  if (!dst) return;
  try {
    const p = await invoke<string>("copy_package", { srcDir: store.result.package_dir, dstRoot: dst });
    store.showToast(t("scene.toastExport", { path: p }));
  } catch (e) {
    store.push("error", String(e));
  }
}

/**
 * 見出しの数値 (rev36)。正本は promo.json の `run_stats` で、実行直後の stage は経過時間のためだけに使う。
 * 履歴から開いた run は stage を持たないので、そこを描くと無い記録 (0 回 / 0.000 USD) が出る。
 */
const header = computed(() => {
  const empty = { attempts: 0, cost_usd: null, duration_ms: 0, violations: [] };
  return runHeaderStats(store.result?.promo.run_stats, store.result?.analyze ?? empty, store.result?.plan ?? empty);
});

// 参照画像の拡大表示 (生成済みのものだけを並べる)。
const refItems = computed(() =>
  (promo.value?.plan.scenes ?? [])
    .filter((s) => store.imageUrls[s.scene_id])
    .map((s) => ({ key: String(s.scene_id), url: store.imageUrls[s.scene_id], title: `Scene ${s.scene_id}`, subtitle: s.reference_image ?? "" })),
);
const refLightbox = ref<number | null>(null);
function openRef(sceneId: number) {
  const i = refItems.value.findIndex((it) => it.key === String(sceneId));
  if (i >= 0) refLightbox.value = i;
}
</script>

<template>
  <!-- 案内 (rev44) の 4 歩目: 出力エリア全体。 -->
  <div class="panel wrap" data-tour="result">
    <template v-if="!promo">
      <h2>{{ store.running ? t('scene.runningTitle') : t('scene.result') }}</h2>
      <!-- rev49: 実行中は案内ではなく、段と経過時間を出す (固まって見せない)。 -->
      <div v-if="store.running" class="empty-guide running-block" data-testid="running-block">
        <Icon name="refresh" :size="32" class="guide-icon spin" />
        <ol class="phases">
          <li v-for="s in steps" :key="s.phase" :class="s.state">
            <span class="dot"></span>
            <span>{{ t(phaseKey[s.phase]) }}</span>
          </li>
        </ol>
        <p class="muted mono elapsed">{{ t('scene.elapsed', { t: elapsed }) }}</p>
        <p v-if="lastText" class="muted last">{{ lastText }}</p>
      </div>
      <div v-else class="empty-guide">
        <Icon name="sparkles" :size="32" class="guide-icon" />
        <p class="muted">{{ t('scene.emptyGuide') }}</p>
      </div>
    </template>

    <template v-else>
      <div class="head">
        <div>
          <div class="app">{{ promo.summary.app_name }}</div>
          <div class="hook">{{ promo.summary.hook_copy }}</div>
          <div class="muted" style="font-size: var(--fs-sm)">{{ promo.summary.one_liner }} · {{ promo.summary.target_audience }}</div>
        </div>
        <div class="stats">
          <span class="chip">{{ promo.plan.total_seconds }}s · {{ promo.plan.aspect }}</span>
          <span v-if="header.costKnown" class="chip" :title="header.costTitle">{{ header.costLabel }}</span>
          <span v-if="header.attemptsKnown" class="chip" :class="header.attempts.retried ? 'accent' : ''" :title="header.attempts.title">
            {{ t('scene.attempts', { attempts: header.attempts.text }) }}
          </span>
        </div>
      </div>

      <details class="sum">
        <summary>{{ t('scene.differentiators') }}</summary>
        <div class="sum-body">
          <ul class="differentiators">
            <li v-for="d in promo.summary.differentiators" :key="d">{{ d }}</li>
          </ul>
          <div class="muted visual-meta" style="font-size: var(--fs-md)">
            <span>mood: {{ promo.summary.visual_identity.mood }}</span>
            <div class="palette-row">
              <span>palette:</span>
              <span v-for="c in promo.summary.visual_identity.palette" :key="c" class="swatch" :style="{ background: c.match(/#[0-9a-fA-F]{6}/)?.[0] ?? 'transparent' }" :title="c"></span>
            </div>
            <span v-if="store.images?.anchor">anchor: {{ store.images.anchor }}</span>
          </div>
        </div>
      </details>

      <div class="toolbar">
        <label class="row" style="gap: 6px">
          <span class="muted" style="font-size: var(--fs-sm)">{{ t('scene.copyTarget') }}</span>
          <select v-model="target" :disabled="store.running" style="width: auto">
            <option value="minimax">{{ t('scene.targetMinimax') }}</option>
            <option value="generic">{{ t('scene.targetGeneric') }}</option>
          </select>
        </label>
        <div class="spacer"></div>
        <button class="btn small" :disabled="store.running" @click="copyAll">
          <Icon name="copy" :size="13" />
          <span>{{ t('scene.copyAll') }}</span>
        </button>
        <button class="btn small" :disabled="store.running" @click="openPackage">
          <Icon name="folder" :size="13" />
          <span>{{ t('scene.openPackage') }}</span>
        </button>
        <button class="btn small" :disabled="store.running" @click="copyPackage">
          <Icon name="download" :size="13" />
          <span>{{ t('scene.exportPackage') }}</span>
        </button>
        <!-- アプリ固有の重要アクション: テキスト「参照画像を生成」は維持 -->
        <button class="btn small primary" :disabled="store.imaging || store.running" @click="store.makeImages()">
          <Icon :name="store.imaging ? 'refresh' : 'image'" :size="13" :class="{ spin: store.imaging }" />
          <span>{{ store.imaging ? t('scene.makingImages') : t('scene.makeImages') }}</span>
        </button>
      </div>
      <div v-if="store.images?.truncated" class="muted" style="font-size: var(--fs-sm); margin: 4px 0">{{ t('scene.refsTruncated', { detail: store.images?.truncated ?? '' }) }}</div>

      <!-- spec 02 Phase 3 (案 A): 15 秒マルチショット (Ref2VA) 実験出力。 -->
      <details class="multishot-box" :open="multishotOpen" @toggle="onMultishotToggle">
        <summary>
          <span>{{ t('scene.multishotTitle') }}</span>
          <span class="chip">{{ t('scene.experimental') }}</span>
        </summary>
        <div class="multishot-body">
          <p class="muted multishot-note">{{ t('scene.multishotNote') }}</p>
          <div v-for="c in multishotChunks" :key="c.chunk_index" class="multishot-row">
            <div class="multishot-head">
              <strong>{{ t('scene.multishotClip', { n: c.chunk_index, sec: c.total_seconds, range: sceneRangeLabel(c.scene_ids) }) }}</strong>
              <span class="chip" :class="c.exceeds_h3_limit ? 'fl2va-warn' : ''" :title="c.exceeds_h3_limit ? t('scene.multishotOverLimit') : ''">
                {{ t('scene.multishotChars', { n: c.char_count.toLocaleString() }) }}
              </span>
              <button
                class="btn small"
                :class="{ ok: copiedChunkIdx === c.chunk_index }"
                :disabled="store.running || c.missing_scene_ids.length > 0"
                @click="copyMultishot(c)"
              >
                <Icon :name="copiedChunkIdx === c.chunk_index ? 'check' : 'copy'" :size="13" />
                <span>{{ copiedChunkIdx === c.chunk_index ? t('scene.multishotCopied') : t('scene.multishotCopy') }}</span>
              </button>
            </div>
            <div v-if="c.missing_scene_ids.length > 0" class="warn multishot-files">
              {{ t('scene.multishotMissingImages', { ids: c.missing_scene_ids.join(', #') }) }}
            </div>
            <div v-else class="muted mono multishot-files">
              {{ formatPictureOrder(c.picture_files) }}
            </div>
          </div>
        </div>
      </details>

      <div class="scene-list">
        <!-- 尺の合計と指定のずれ。**直さない、出すだけ** (契約 SceneEdit.duration)。 -->
        <p v-if="durationDrift !== 0" class="muted note drift">
          <Rich :text="t(durationDrift > 0 ? 'scene.driftOver' : 'scene.driftUnder', { n: Math.abs(durationDrift), total: promo.plan.total_seconds })" />
        </p>
        <div v-for="(s, i) in scenes" :key="s.scene_id" class="scene-card">
          <div class="scene-head">
            <span class="num">#{{ s.scene_id }}</span>
            <!-- rev55: 番号は合成と同じ規則 (選び直しが勝つ) で、1 始まり。以前は plan の番号を 0 始まりで出していた。 -->
            <span class="chip" :class="s.cut_kind === 'product' ? 'accent' : ''">{{ snapshotChipLabel(s, promo.plate_overrides?.[s.scene_id]) }}</span>
            <span class="chip">{{ s.duration_seconds }}s</span>
            <span class="chip">{{ s.shot_type }}</span>
            <span class="copytext">{{ s.copy_text }}</span>
            <div class="scene-actions">
              <template v-if="editingSceneId === s.scene_id">
                <button class="btn small primary" :disabled="savingPrompts" :title="t('common.save')" @click="savePrompts(s.scene_id)">
                  <Icon :name="savingPrompts ? 'refresh' : 'check'" :size="13" />
                  <span>{{ t('common.save') }}</span>
                </button>
                <button class="btn icon-only small" :disabled="savingPrompts" :title="t('common.cancel')" @click="editingSceneId = null">
                  <Icon name="x" :size="13" />
                </button>
              </template>
              <button v-else class="btn icon-only small" :disabled="store.running" :title="t('scene.editPrompts')" @click="startEdit(s)">
                <Icon name="edit" :size="13" />
              </button>
              <!-- 並び替え / 複製 / 削除 (rev43)。**端と限界では押せない** — 拒否は backend にもあるが、
                   押せるのに必ず失敗するボタンは出さない。 -->
              <button class="btn icon-only small" :disabled="busyScene || i === 0" :title="t('scene.moveUp')" @click="edit('move_up', s.scene_id)">
                <Icon name="chevron-up" :size="13" />
              </button>
              <button
                class="btn icon-only small"
                :disabled="busyScene || i === scenes.length - 1"
                :title="t('scene.moveDown')"
                @click="edit('move_down', s.scene_id)"
              >
                <Icon name="chevron-down" :size="13" />
              </button>
              <button class="btn icon-only small" :disabled="busyScene || scenes.length >= 8" :title="t('scene.duplicate')" @click="edit('duplicate', s.scene_id)">
                <Icon name="plus" :size="13" />
              </button>
              <button class="btn icon-only small" :disabled="busyScene || scenes.length <= 3" :title="t('scene.remove')" @click="askRemove(s.scene_id)">
                <Icon name="trash" :size="13" />
              </button>
              <button
                class="btn small copy-btn"
                :disabled="store.running"
                :class="{ ok: copiedSceneId === s.scene_id }"
                :title="copiedSceneId === s.scene_id ? t('scene.copiedPrompt') : t('scene.copyPrompt')"
                @click="copyScene(s)"
              >
                <Icon :name="copiedSceneId === s.scene_id ? 'check' : 'copy'" :size="13" />
                <span>{{ copiedSceneId === s.scene_id ? t('scene.copiedPrompt') : t('common.copy') }}</span>
              </button>
            </div>
          </div>
          <div class="scene-body">
            <div class="prompts-col">
              <div class="muted prompt-label">{{ t('scene.motionPrompt') }}</div>
              <textarea v-if="editingSceneId === s.scene_id" v-model="draft.motion" class="mono prompt-edit" rows="3"></textarea>
              <pre v-else class="block mono">{{ s.motion_prompt }}</pre>
              <details class="muted prompt-details" :open="editingSceneId === s.scene_id">
                <summary>{{ t('scene.videoPromptFallback') }}</summary>
                <textarea v-if="editingSceneId === s.scene_id" v-model="draft.video" class="mono prompt-edit" rows="4"></textarea>
                <pre v-else class="block mono">{{ s.video_prompt }}</pre>
              </details>
            </div>
            <div class="ref-col">
              <img v-if="store.imageUrls[s.scene_id]" :src="store.imageUrls[s.scene_id]" :alt="'scene ' + s.scene_id" class="zoom" :class="{ disabled: store.running }" :title="t('scene.zoomTitle')" @click="store.running ? undefined : openRef(s.scene_id)" />
              <div v-else class="noimg muted">
                <template v-if="store.images?.results.find((r) => r.scene_id === s.scene_id && !r.ok)">
                  <span class="warn">{{ store.images!.results.find((r) => r.scene_id === s.scene_id)!.error }}</span>
                </template>
                <template v-else>{{ t('scene.noImage') }}</template>
              </div>
              <CaptionEditor v-if="store.imageUrls[s.scene_id]" :scene-id="s.scene_id" :has-text="!!s.copy_text.trim()" :is-product="s.cut_kind === 'product'"
                :copy-text="s.copy_text" :original-copy="promo.original_copy?.[s.scene_id] ?? null"
                :snapshots="promo.snapshot_paths" :llm-snapshot="s.snapshot_index ?? null" />
              <details class="muted prompt-details">
                <summary>{{ s.cut_kind === 'product' ? t('scene.backdropPrompt') : t('scene.imagePrompt') }}</summary>
                <pre class="block mono">{{ s.image_prompt }}</pre>
              </details>
            </div>
          </div>
          <!-- spec 02 Phase 2 (案 A): 隣り合う 2 シーンを FL2VA (始点+終点 2 枚) で繋ぐコピー導線。 -->
          <div v-if="i < scenes.length - 1" class="fl2va-bar">
            <button
              class="btn small"
              :class="{ ok: copiedFl2vaId === s.scene_id }"
              :disabled="store.running || pairSuitability(i) === 'unavailable'"
              :title="pairSuitability(i) === 'unavailable' ? t('scene.fl2vaUnavailableTitle') : pairSuitability(i) === 'caution' ? t('scene.fl2vaCautionTitle') : ''"
              @click="copyFl2va(s)"
            >
              <Icon :name="copiedFl2vaId === s.scene_id ? 'check' : 'copy'" :size="13" />
              <span>{{ copiedFl2vaId === s.scene_id ? t('scene.fl2vaCopied') : t('scene.fl2vaCopy') }}</span>
            </button>
            <span v-if="pairSuitability(i) === 'recommended'" class="chip fl2va-ok">{{ t('scene.fl2vaRecommended') }}</span>
            <span v-else-if="pairSuitability(i) === 'caution'" class="chip fl2va-warn" :title="t('scene.fl2vaCautionTitle')">{{ t('scene.fl2vaCaution') }}</span>
            <span v-if="s.reference_image && scenes[i + 1]?.reference_image" class="muted mono fl2va-files">
              {{ s.reference_image }} → {{ scenes[i + 1].reference_image }}
            </span>
          </div>
        </div>
      </div>
      <Lightbox v-if="refLightbox !== null && refItems.length" :items="refItems" :index="Math.min(refLightbox, refItems.length - 1)" @update:index="refLightbox = $event" @close="refLightbox = null" />
    </template>
  </div>
</template>

<style scoped>
.wrap {
  min-height: 100%;
}
.empty-guide {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  padding: 48px 24px;
  text-align: center;
}
.guide-icon {
  color: rgb(var(--accent2) / 0.5);
  margin-bottom: 12px;
}
/* rev49: 実行中ブロック。段の一覧は done / active / todo で描き分ける。 */
.running-block .guide-icon {
  color: rgb(var(--accent) / 0.9);
}
.phases {
  list-style: none;
  margin: 0 0 12px;
  padding: 0;
  display: flex;
  flex-wrap: wrap; /* 狭いペインでは段ごと折り返す (名前の途中で折らない。800px 幅で実測) */
  justify-content: center;
  gap: 10px 18px;
  font-size: var(--fs-md);
}
.phases li {
  display: flex;
  align-items: center;
  gap: 8px;
  white-space: nowrap;
  color: rgb(var(--text) / 0.45);
}
.phases li.done {
  color: rgb(var(--text) / 0.7);
}
.phases li.active {
  color: rgb(var(--accent));
  font-weight: var(--fw-semi);
}
.phases .dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: currentColor;
}
.phases li.active .dot {
  box-shadow: 0 0 0 4px rgb(var(--accent) / 0.25);
}
.elapsed {
  margin: 0 0 6px;
}
.last {
  max-width: 560px;
  margin: 0;
  font-size: var(--fs-sm);
}
.head {
  display: flex;
  justify-content: space-between;
  gap: 12px;
  align-items: flex-start;
  margin-bottom: 8px;
}
.app {
  font-size: var(--fs-h-xl);
  font-weight: var(--fw-bold);
  letter-spacing: -0.01em;
}
.hook {
  font-size: var(--fs-h-lg);
  color: rgb(var(--accent));
  margin: 3px 0 5px;
}
.stats {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
  justify-content: flex-end;
}
.sum {
  margin: 10px 0;
  border-radius: var(--radius-md);
  border: 1px solid rgb(var(--line-subtle, var(--line)));
  background: rgb(var(--panel-hover) / 0.5);
  padding: 8px 12px;
}
.sum summary {
  cursor: pointer;
  color: rgb(var(--muted));
  font-size: var(--fs-md);
  font-weight: var(--fw-semi);
  user-select: none;
}
.sum-body {
  margin-top: 8px;
}
.differentiators {
  margin: 4px 0 8px 18px;
  padding: 0;
}
.visual-meta {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.palette-row {
  display: flex;
  align-items: center;
  gap: 4px;
}
.swatch {
  display: inline-block;
  width: 16px;
  height: 16px;
  border-radius: 4px;
  border: 1px solid rgb(var(--line));
  vertical-align: middle;
  box-shadow: var(--shadow-sm);
}
.toolbar {
  display: flex;
  gap: 8px;
  align-items: center;
  flex-wrap: wrap;
  padding: 10px 12px;
  background: rgb(var(--panel) / 0.55);
  border: 1px solid rgb(var(--line) / 0.55);
  border-radius: var(--radius-md);
  margin: 12px 0;
}
.spacer {
  flex: 1;
}
.scene-list {
  display: flex;
  flex-direction: column;
  gap: 14px;
  margin-top: 8px;
}
.scene-card {
  border: 1px solid rgb(var(--line) / 0.65);
  border-radius: var(--radius-lg);
  padding: 18px 20px;
  background: rgb(var(--panel) / 0.85);
  box-shadow: var(--shadow-sm);
  transition: border-color var(--trans-fast), box-shadow var(--trans-fast), transform var(--trans-fast);
}
.scene-card:hover {
  border-color: rgb(var(--accent2) / 0.45);
  box-shadow: var(--shadow-md);
}
.scene-head {
  display: flex;
  gap: 8px;
  align-items: center;
  flex-wrap: wrap;
  padding-bottom: 12px;
  border-bottom: 1px solid rgb(var(--line) / 0.4);
}
.scene-actions {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  margin-left: auto;
  flex-wrap: wrap;
}
.num {
  font-weight: var(--fw-bold);
  font-size: var(--fs-lg);
  color: rgb(var(--accent2));
}
.copytext {
  flex: 1;
  font-size: var(--fs-md);
  min-width: 140px;
  font-weight: var(--fw-semi);
}
.copy-btn {
  margin-left: 4px;
}
.copy-btn.ok {
  border-color: rgb(var(--ok));
  color: rgb(var(--ok));
}
.scene-body {
  display: grid;
  /* 黄金比 (1.618 : 1) でプロンプトとプレビュー画像を配分 */
  grid-template-columns: minmax(0, 1.618fr) minmax(240px, 1fr);
  gap: 16px;
  margin-top: 14px;
}
.prompts-col {
  min-width: 0;
}
.prompt-label {
  font-size: var(--fs-xs);
  margin-bottom: 2px;
}
/* 編集モードの入力欄 (rev37)。読むときの `pre.block` と同じ見え方に揃える。 */
.prompt-edit {
  width: 100%;
  font-size: var(--fs-xs);
  line-height: 1.55;
  min-height: 0;
  padding: 8px 10px;
}
.prompt-details {
  margin-top: 6px;
}
.prompt-details summary {
  cursor: pointer;
  user-select: none;
}
.ref-col img {
  width: 100%;
  border-radius: var(--radius-md);
  border: 1px solid rgb(var(--line) / 0.7);
  background: rgb(var(--bg));
  transition: border-color var(--trans-fast), transform var(--trans-fast);
}
.ref-col img.zoom {
  cursor: zoom-in;
}
.ref-col img.zoom:hover {
  border-color: rgb(var(--accent2));
  transform: scale(1.01);
}
.ref-col img.zoom.disabled {
  cursor: default;
  pointer-events: none;
}
.ref-col img.zoom.disabled:hover {
  border-color: rgb(var(--line));
  transform: none;
}
.noimg {
  height: 140px;
  display: flex;
  align-items: center;
  justify-content: center;
  border: 1.5px dashed rgb(var(--line) / 0.7);
  border-radius: var(--radius-md);
  font-size: var(--fs-sm);
  text-align: center;
  padding: 12px;
  background: rgb(var(--bg) / 0.5);
}
.fl2va-bar {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-top: 10px;
  padding-top: 8px;
  border-top: 1px dashed rgb(var(--line) / 0.7);
}
.fl2va-bar .btn.ok {
  border-color: rgb(var(--ok));
  color: rgb(var(--ok));
}
.fl2va-ok {
  border-color: rgb(var(--ok) / 0.45);
  color: rgb(var(--ok));
}
.fl2va-warn {
  border-color: rgb(var(--warn) / 0.45);
  color: rgb(var(--warn));
}
.fl2va-files {
  font-size: var(--fs-xs);
}
.multishot-box {
  margin: 8px 0 4px;
  border: 1px solid rgb(var(--line));
  border-radius: var(--radius-md);
  padding: 8px 12px;
  background: rgb(var(--panel-hover) / 0.18);
}
.multishot-box summary {
  display: flex;
  align-items: center;
  gap: 8px;
  cursor: pointer;
  user-select: none;
  font-size: var(--fs-sm);
  font-weight: var(--fw-bold);
}
.multishot-body {
  margin-top: 8px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.multishot-note {
  margin: 0;
  font-size: var(--fs-xs);
}
.multishot-row {
  border-top: 1px dashed rgb(var(--line) / 0.7);
  padding-top: 8px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.multishot-head {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  font-size: var(--fs-sm);
}
.multishot-head .btn {
  margin-left: auto;
}
.multishot-head .btn.ok {
  border-color: rgb(var(--ok));
  color: rgb(var(--ok));
}
.multishot-files {
  font-size: var(--fs-xs);
  word-break: break-all;
}
</style>
