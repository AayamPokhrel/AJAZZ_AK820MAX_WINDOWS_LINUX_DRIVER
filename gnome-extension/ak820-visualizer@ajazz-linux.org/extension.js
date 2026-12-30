import Cairo from 'cairo';
import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

const UUID = 'ak820-visualizer@ajazz-linux.org';
const FRAME_MS = 33;
const STATE_MS = 50;
const IDLE_OFF_POLL_MS = 250;
const DISABLED_POLL_MS = 1000;
const ACTIVITY_HOLD_SECONDS = 0.75;
const RECONNECT_BACKOFF_SECONDS = 0.5;
const LUT_WIDTH = 64;
const LUT_HEIGHT = 2;
const GLOW_MASK_SIZE = 64;
const GLOW_MASK_HALF = GLOW_MASK_SIZE / 2;
const GLOW_MASK_SCALE = GLOW_MASK_HALF - 1;
const WAVE_GRADIENT_STOPS = 24;
const EDGE_GLOW_STOPS = 24;
const ACTIVE_PANEL_CLASS = 'ak820-panel-active';
const VISUALIZER_STYLES = ['Chaos', 'Chaos2', 'Silk', 'Horizon', 'Warp'];
const SHARED_ENCODER = new TextEncoder();
const SHARED_DECODER = new TextDecoder();
const GET_LIGHTING_STATE_BYTES = SHARED_ENCODER.encode('{"type":"GetLightingState"}\n');

const _paintBox = new Clutter.ActorBox();
const _paintColor = new Cogl.Color();

const GPU_FRAGMENT_DECLARATIONS = `
uniform float u_time;
uniform float u_fade;
uniform float u_beat;
uniform float u_w;
uniform float u_h;
uniform float u_r_tl;
uniform float u_r_tr;
uniform float u_r_br;
uniform float u_r_bl;
uniform int u_mode;

float ak_lut_u(float u) {
    return (0.5 + clamp(u, 0.0, 1.0) * 63.0) / 64.0;
}

vec3 ak_color(float u) {
    return texture2D(cogl_sampler0, vec2(ak_lut_u(u), 0.25)).rgb;
}

float ak_audio(float u) {
    return u_mode == 0 ? 0.0 : texture2D(cogl_sampler0, vec2(ak_lut_u(u), 0.75)).r;
}

vec3 ak_glow(vec2 pos, float cx, float cy, float rx, float ry, vec3 col, float alpha) {
    if (alpha <= 0.004 || rx <= 1.0 || ry <= 1.0)
        return vec3(0.0);
    vec2 d = pos - vec2(cx, cy);
    if (abs(d.x) >= rx || abs(d.y) >= ry)
        return vec3(0.0);
    float r = length(d / vec2(rx, ry));
    if (r >= 1.0)
        return vec3(0.0);
    float m = r < 0.42 ? mix(1.0, 0.56, r / 0.42) : mix(0.56, 0.0, (r - 0.42) / 0.58);
    return col * (alpha * m);
}

float ak_seg_dist(vec2 p, vec2 a, vec2 b) {
    vec2 pa = p - a;
    vec2 ba = b - a;
    float denom = dot(ba, ba);
    float h = denom > 0.0001 ? clamp(dot(pa, ba) / denom, 0.0, 1.0) : 0.0;
    return length(pa - ba * h);
}

float ak_panel_cov(vec2 pos, vec2 size) {
    float maxR = 0.5 * min(size.x, size.y);
    vec2 p = pos - size * 0.5;
    float r = p.y < 0.0
        ? (p.x < 0.0 ? u_r_tl : u_r_tr)
        : (p.x < 0.0 ? u_r_bl : u_r_br);
    r = clamp(r, 0.0, maxR);
    if (r <= 0.0)
        return 1.0;
    vec2 q = abs(p) - size * 0.5 + vec2(r);
    float dist = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    return 1.0 - smoothstep(-0.75, 0.75, dist);
}
`;

const GPU_FRAGMENT_CODE = `
vec2 uv = cogl_tex_coord_in[0].xy;
float w = max(1.0, u_w);
float h = max(1.0, u_h);
vec2 pos = uv * vec2(w, h);
float t = u_time;
float fade = clamp(u_fade, 0.0, 1.0);
bool music = u_mode > 0;
vec3 accum = vec3(0.0);

if (u_mode == 5) {
    for (int i = 0; i < 24; i++) {
        float u = float(i) / 23.0;
        float audio = ak_audio(u);
        vec3 col = ak_color(u);
        float travel = fract(u + t * (0.09 + audio * 0.24 + u_beat * 0.08));
        float x = travel * w;
        float y = h * 0.5 + sin(float(i) * 1.9 + t * 2.2) * h * (0.14 + audio * 0.28);
        float rx = (w / 24.0) * (2.1 + audio * 2.2) * (1.1 + (1.0 - travel) * 0.9);
        float ry = h * (1.05 + audio * 1.45 + u_beat * 0.45) * 0.75;
        float alpha = (0.14 + audio * 0.52 + u_beat * 0.14) * fade * (0.72 + audio * 0.85);
        accum += ak_glow(pos, x, y, rx, ry, col, alpha);
    }
    for (int i = 0; i < 28; i++) {
        float fi = float(i);
        float seed = fi / 28.0;
        float audioSeed = ak_audio(seed);
        float u = fract(seed + t * (0.06 + audioSeed * 0.22 + u_beat * 0.08));
        float len = w * (0.014 + ak_audio(u) * 0.055 + u_beat * 0.02);
        float x0 = u * w;
        float x1 = min(w, x0 + len);
        if (pos.x + 3.0 >= x0 && pos.x - 3.0 <= x1) {
            float band = ak_audio(u);
            float centerY = h * 0.5;
            float spread = h * (0.1 + (1.0 - seed) * 0.34);
            float y0 = centerY + sin(fi * 2.1 + t * 2.2) * spread;
            float y1 = centerY + (y0 - centerY) * 0.48;
            float dist = ak_seg_dist(pos, vec2(x0, y0), vec2(x1, y1));
            float hw = 0.45 + band * 0.7;
            float cov = 1.0 - smoothstep(max(0.0, hw - 0.65), hw + 0.65, dist);
            vec3 col = ak_color(u);
            accum += col * (cov * clamp((0.26 + band * 0.65) * fade, 0.0, 1.0));
        }
    }
} else {
    int count = u_mode == 1 ? 22 : (u_mode == 2 ? 26 : (u_mode == 3 ? 18 : (u_mode == 4 ? 16 : 24)));
    int centerIdx = int(floor(uv.x * float(count - 1) + 0.5));
    for (int off = -7; off <= 7; off++) {
        int idx = centerIdx + off;
        if (idx < 0 || idx >= count)
            continue;
        float fi = float(idx);
        float u = fi / max(1.0, float(count - 1));
        vec3 col = ak_color(u);
        float peak = max(col.r, max(col.g, col.b));
        if (!music && peak < 0.015)
            continue;
        float audio = music ? ak_audio(u) : 0.0;
        float x = u * w;
        float y = h * 0.5;
        float rx = (w / float(count)) * (music ? 2.1 + audio * 2.2 : 1.75 + peak * 0.75);
        float ry = h * (music ? 1.05 + audio * 1.45 + u_beat * 0.45 : 1.15 + peak * 0.5);
        float alpha = (music ? 0.14 + audio * 0.52 + u_beat * 0.14 : 0.24 + peak * 0.48) * fade;
        if (u_mode == 1) {
            x += sin(t * (1.45 + fi * 0.04) + fi * 5.9) * (w / 22.0) * (0.45 + audio * 1.2);
            y += sin(t * 2.3 + fi * 4.3) * h * (0.14 + audio * 0.36);
            rx *= 0.85 + 0.35 * abs(sin(t * 2.6 + fi * 3.1));
            alpha *= 0.85 + audio * 0.75;
        } else if (u_mode == 2) {
            float layer = mod(fi, 2.0);
            x += sin(t * (1.05 + layer * 1.35) + fi * 2.7) * (w / 26.0) * (0.65 + audio * 0.8);
            y = h * (layer > 0.5 ? 0.42 : 0.68) + sin(t * 2.9 + fi * 1.7) * h * (0.12 + audio * 0.25);
            rx *= layer > 0.5 ? 0.9 : 1.25;
            alpha *= layer > 0.5 ? 0.72 : 0.58;
        } else if (u_mode == 3) {
            x += sin(t * 0.7 + u * 8.5) * (w * 0.018);
            y += sin(u * 9.5 - t * 1.5) * h * (0.16 + audio * 0.34);
            rx *= 1.35;
            alpha *= 0.82 + audio * 0.5;
        } else if (u_mode == 4) {
            x += sin(t * 0.4 + u * 3.6) * (w * 0.012);
            y = h * 0.74 - audio * h * 0.24;
            rx *= 1.55;
            ry *= 0.9 + audio * 0.8;
            alpha *= 0.85 + audio * 0.45;
        } else {
            x += sin(t * 0.45 + u * 5.0) * (w * 0.005);
            y += sin(t * 0.65 + u * 6.0) * (h * 0.06);
        }
        accum += ak_glow(pos, x, y, rx, ry, col, alpha);
    }

    if (u_mode == 2) {
        int pi = int(clamp(floor(uv.x * 48.0), 0.0, 47.0));
        float stepW = w / 48.0;
        for (int off = -2; off <= 2; off++) {
            int idx = pi + off;
            if (idx < 0 || idx >= 48)
                continue;
            float u = (float(idx) + 0.5) / 48.0;
            float audio = ak_audio(u);
            if (audio <= 0.015)
                continue;
            float barH = max(3.0, h * (0.22 + audio * 0.88 + u_beat * 0.16));
            accum += ak_glow(pos, u * w, h - barH * 0.25, stepW * 0.92, barH * 0.9, ak_color(u), (0.22 + audio * 0.55) * fade);
        }
    } else if (u_mode == 4) {
        int ci = int(clamp(floor(uv.x * 32.0), 0.0, 31.0));
        for (int off = -3; off <= 3; off++) {
            int idx = ci + off;
            if (idx < 0 || idx >= 32)
                continue;
            float u = (float(idx) + 0.5) / 32.0;
            float audio = ak_audio(u);
            float shimmer = 0.65 + 0.35 * sin(t * 2.4 + u * 19.0);
            float rx = (w / 32.0) * (1.2 + audio * 0.8);
            float ry = h * (0.55 + audio * 1.15);
            accum += ak_glow(pos, u * w, h * 0.76, rx, ry, ak_color(u), (0.14 + audio * 0.58) * shimmer * fade);
        }
    }

    if (music) {
        float audio = ak_audio(uv.x);
        vec3 wcol = ak_color(uv.x);
        float phase = u_mode == 4 ? t * 1.2 : t * 2.0;
        float freq = u_mode == 4 ? 16.0 : 22.0;
        float ampScale = u_mode == 3 ? 0.56 : 0.48;
        float halfW = u_mode == 3 ? 0.75 : 0.575;
        float amp = 1.0 + audio * (h * ampScale) + u_beat * h * 0.12;
        float waveAlpha = clamp((0.28 + audio * 0.62) * fade, 0.0, 1.0);
        int layers = u_mode == 3 ? 3 : 2;
        float layerCenterBias = 0.5 * float(layers - 1);
        for (int l = 0; l < 3; l++) {
            if (l >= layers)
                break;
            float fl = float(l);
            float center = h * (0.52 + (fl - layerCenterBias) * 0.12);
            float arg = uv.x * freq - phase + fl * 0.85;
            float yWave = center + sin(arg) * amp;
            float slope = cos(arg) * freq * amp / w;
            float dist = abs(pos.y - yWave) / sqrt(1.0 + slope * slope);
            float lineCov = 1.0 - smoothstep(max(0.0, halfW - 0.65), halfW + 0.65, dist);
            accum += wcol * (lineCov * waveAlpha);
        }
    }
}

if (pos.y >= h - 2.2) {
    vec3 ecol = ak_color(uv.x);
    float peak = max(ecol.r, max(ecol.g, ecol.b));
    float lvl = music ? ak_audio(uv.x) : peak;
    if (lvl > 0.02) {
        float edgeCov = smoothstep(h - 2.1, h - 1.3, pos.y);
        accum += ecol * (edgeCov * clamp((0.14 + lvl * 0.46) * fade, 0.0, 1.0));
    }
}

float bgAlpha = clamp((0.74 + u_beat * 0.08) * fade, 0.0, 1.0);
vec3 colOut = min(vec3(1.0), vec3(0.014, 0.018, 0.032) * bgAlpha + accum);
float maxC = max(colOut.r, max(colOut.g, colOut.b));
float alphaOut = clamp(max(bgAlpha, maxC), 0.0, 1.0);
float cov = ak_panel_cov(pos, vec2(w, h));
cogl_color_out = vec4(colOut, alphaOut) * (cov * cogl_color_in.a);
`;

let _sharedGpuSnippet = null;
function getGpuSnippet() {
    if (!_sharedGpuSnippet) {
        _sharedGpuSnippet = Cogl.Snippet.new(
            Cogl.SnippetHook.FRAGMENT,
            GPU_FRAGMENT_DECLARATIONS,
            null
        );
        _sharedGpuSnippet.set_replace(GPU_FRAGMENT_CODE);
    }
    return _sharedGpuSnippet;
}

const Ak820PanelGpuEffect = GObject.registerClass(
class Ak820PanelGpuEffect extends Clutter.Effect {
    _init(view) {
        super._init();
        this._view = view;
    }

    vfunc_paint_node(node, paintContext) {
        const view = this._view;
        if (!view || view.destroyed || !view.visible || view.gpuFailed)
            return;
        const actor = this.get_actor();
        if (!actor)
            return;
        const width = actor.width;
        const height = actor.height;
        if (width <= 0 || height <= 0)
            return;

        const fb = paintContext?.get_framebuffer?.();
        const coglCtx = fb?.get_context?.() ?? global.stage?.context?.get_backend?.()?.get_cogl_context?.();
        if (!coglCtx)
            return;

        if (!view._prepareGpu(coglCtx, width, height, actor.get_paint_opacity() / 255))
            return;

        const pNode = new Clutter.PipelineNode(view._gpuPipeline);
        pNode.set_name('Ak820VisualizerGpu');
        _paintBox.init(0, 0, width, height);
        pNode.add_texture_rectangle(_paintBox, 0.0, 0.0, 1.0, 1.0);
        node.add_child(pNode);
    }
});

function clamp01(value) {
    return Math.max(0, Math.min(1, value));
}

function formatModeLabel(state) {
    if (!state)
        return 'AK820 Max · Daemon offline';
    if (!state.enabled)
        return 'AK820 Max · Lighting Off';
    const category = String(state.category || 'effect').toLowerCase();
    if (category === 'music')
        return `AK820 Max · Music (${state.visualizer || 'Chaos'})`;
    if (category === 'canvas')
        return 'AK820 Max · Custom Paint';
    const effect = String(state.effect || 'effect')
        .split('-')
        .map(part => (part ? part[0].toUpperCase() + part.slice(1) : ''))
        .join(' ');
    return `AK820 Max · ${effect}`;
}

class PanelVisualizerView {
    constructor(onStateUpdated) {
        this.colors = Array.from({length: 64}, () => [0, 0, 0]);
        this.displayColors = Array.from({length: 64}, () => [0, 0, 0]);
        this.audioBands = Array.from({length: 16}, () => 0);
        this.displayBands = Array.from({length: 16}, () => 0);
        this.category = 'effect';
        this.effect = 'effect';
        this.visualizerStyle = 'Chaos';
        this.mode = 'effect';
        this.enabled = false;
        this.panelEnabled = true;
        this.connected = false;
        this.intensity = 0;
        this.displayIntensity = 0;
        this.beat = false;
        this.beatPulse = 0;

        this.started = GLib.get_monotonic_time() / 1e6;
        this.lastFrameTime = this.started;
        this.lastSeen = -Infinity;
        this.lastActivity = -Infinity;
        this.hasColors = false;
        this.fade = 0;
        this.visible = false;
        this.destroyed = false;
        this.panelDestroyed = false;
        this.onStateUpdated = onStateUpdated;
        this._rgbScratch = [0, 0, 0];
        this._panelRadii = [0, 0, 0, 0];
        this._glowMask = null;
        this._lutBytes = new Uint8Array(LUT_WIDTH * LUT_HEIGHT * 4);
        this._lutDirty = true;
        this._gpuFailed = false;
        this._gpuCtx = null;
        this._gpuPipeline = null;
        this._lutTex = null;
        this._gpuLocs = null;
        this._gpuEffect = null;
        this.usingGpu = true;

        this.area = new Clutter.Actor({
            name: 'ak820-panel-field',
            reactive: false,
            x_expand: false,
            y_expand: false,
            accessible_name: 'AK820 keyboard lighting field',
        });
        this._gpuEffect = new Ak820PanelGpuEffect(this);
        this.area.add_effect(this._gpuEffect);
        this.area.hide();
        this.repaintId = 0;
        const actor = this.area;
        this.mappedId = actor.connect('notify::mapped', () => {
            this.area?.get_parent()?.invalidate_paint_volume();
        });
        this.areaDestroyId = actor.connect('destroy', () => {
            if (this.area === actor) {
                this.destroyed = true;
                this._stopTick();
            }
        });
        this.panelDestroyId = Main.panel?.connect('destroy', () => {
            this.panelDestroyed = true;
        }) ?? 0;
        this.tick = 0;
    }

    get gpuFailed() {
        return this._gpuFailed;
    }

    _fallbackToCairo(err) {
        if (this.destroyed || this._gpuFailed)
            return;
        this._gpuFailed = true;
        this.usingGpu = false;
        console.warn(`[ak820-visualizer] GPU shader fallback to Cairo: ${err?.message ?? err}`);

        const oldArea = this.area;
        const parent = oldArea?.get_parent?.();
        const x = oldArea?.x ?? 0;
        const y = oldArea?.y ?? 0;
        const width = oldArea?.width ?? 1;
        const height = oldArea?.height ?? 1;

        const oldMappedId = this.mappedId;
        const oldDestroyId = this.areaDestroyId;
        this._glowMask = this._createGlowMaskSurface();
        const fallback = new St.DrawingArea({
            style_class: 'ak820-panel-field',
            reactive: false,
            can_focus: false,
            x_expand: false,
            y_expand: false,
            accessible_name: 'AK820 keyboard lighting field',
        });
        fallback.set_position(x, y);
        fallback.set_size(width, height);
        if (!this.visible)
            fallback.hide();
        this.repaintId = fallback.connect('repaint', () => this._paint());
        this.mappedId = fallback.connect('notify::mapped', () => {
            this.area?.get_parent()?.invalidate_paint_volume();
        });
        if (parent) {
            parent.add_child(fallback);
            parent.invalidate_paint_volume();
        }
        this.area = fallback;
        this.areaDestroyId = fallback.connect('destroy', () => {
            if (this.area === fallback) {
                this.destroyed = true;
                this._stopTick();
            }
        });

        this._gpuEffect = null;
        this._gpuPipeline = null;
        this._lutTex = null;
        this._gpuCtx = null;
        if (oldArea) {
            if (oldMappedId)
                oldArea.disconnect(oldMappedId);
            if (oldDestroyId)
                oldArea.disconnect(oldDestroyId);
            oldArea.destroy();
        }
    }

    _syncLutBytes() {
        const bytes = this._lutBytes;
        const colors = this.displayColors;
        const cLen = colors.length;
        for (let i = 0; i < LUT_WIDTH; i++) {
            const off = i * 4;
            if (cLen > 0) {
                const scaled = (i / (LUT_WIDTH - 1)) * (cLen - 1);
                const l = scaled | 0;
                const r = l + 1 < cLen ? l + 1 : l;
                const b = scaled - l;
                const inv = 1 - b;
                bytes[off] = Math.round(clamp01(colors[l][0] * inv + colors[r][0] * b) * 255);
                bytes[off + 1] = Math.round(clamp01(colors[l][1] * inv + colors[r][1] * b) * 255);
                bytes[off + 2] = Math.round(clamp01(colors[l][2] * inv + colors[r][2] * b) * 255);
            } else {
                bytes[off] = 0;
                bytes[off + 1] = 0;
                bytes[off + 2] = 0;
            }
            bytes[off + 3] = 255;

            const boff = (LUT_WIDTH + i) * 4;
            const lvl = Math.round(clamp01(this._audioAt(i / (LUT_WIDTH - 1))) * 255);
            bytes[boff] = lvl;
            bytes[boff + 1] = lvl;
            bytes[boff + 2] = lvl;
            bytes[boff + 3] = 255;
        }
    }

    _modeId() {
        if (this.category !== 'music')
            return 0;
        switch (this.mode) {
            case 'chaos2': return 2;
            case 'silk': return 3;
            case 'horizon': return 4;
            case 'warp': return 5;
            default: return 1;
        }
    }

    _prepareGpu(coglCtx, width, height, actorOpacity) {
        try {
            if (this._gpuCtx !== coglCtx || !this._gpuPipeline || !this._lutTex) {
                const tex = Cogl.Texture2D.new_with_size(coglCtx, LUT_WIDTH, LUT_HEIGHT);
                tex.set_components(Cogl.TextureComponents.RGBA);
                tex.allocate();

                const pipeline = Cogl.Pipeline.new(coglCtx);
                pipeline.set_layer_texture(0, tex);
                pipeline.set_layer_filters(0, Cogl.PipelineFilter.LINEAR, Cogl.PipelineFilter.LINEAR);
                pipeline.set_layer_wrap_mode(0, Cogl.PipelineWrapMode.CLAMP_TO_EDGE);
                pipeline.add_snippet(getGpuSnippet());

                this._lutTex = tex;
                this._gpuPipeline = pipeline;
                this._gpuCtx = coglCtx;
                this._lutDirty = true;
                this._gpuLocs = {
                    time: pipeline.get_uniform_location('u_time'),
                    fade: pipeline.get_uniform_location('u_fade'),
                    beat: pipeline.get_uniform_location('u_beat'),
                    w: pipeline.get_uniform_location('u_w'),
                    h: pipeline.get_uniform_location('u_h'),
                    rtl: pipeline.get_uniform_location('u_r_tl'),
                    rtr: pipeline.get_uniform_location('u_r_tr'),
                    rbr: pipeline.get_uniform_location('u_r_br'),
                    rbl: pipeline.get_uniform_location('u_r_bl'),
                    mode: pipeline.get_uniform_location('u_mode'),
                };
            }

            if (this._lutDirty) {
                this._syncLutBytes();
                this._lutTex.set_region(
                    0, 0, 0, 0,
                    LUT_WIDTH, LUT_HEIGHT,
                    LUT_WIDTH, LUT_HEIGHT,
                    Cogl.PixelFormat.RGBA_8888_PRE,
                    LUT_WIDTH * 4,
                    this._lutBytes
                );
                this._lutDirty = false;
            }

            const p = this._gpuPipeline;
            const locs = this._gpuLocs;
            const t = GLib.get_monotonic_time() / 1e6 - this.started;
            if (locs.time >= 0) p.set_uniform_1f(locs.time, t);
            if (locs.fade >= 0) p.set_uniform_1f(locs.fade, this.fade);
            if (locs.beat >= 0) p.set_uniform_1f(locs.beat, this.beatPulse);
            if (locs.w >= 0) p.set_uniform_1f(locs.w, width);
            if (locs.h >= 0) p.set_uniform_1f(locs.h, height);
            if (locs.rtl >= 0) p.set_uniform_1f(locs.rtl, this._panelRadii[0]);
            if (locs.rtr >= 0) p.set_uniform_1f(locs.rtr, this._panelRadii[1]);
            if (locs.rbr >= 0) p.set_uniform_1f(locs.rbr, this._panelRadii[2]);
            if (locs.rbl >= 0) p.set_uniform_1f(locs.rbl, this._panelRadii[3]);
            if (locs.mode >= 0) p.set_uniform_1i(locs.mode, this._modeId());

            _paintColor.init_from_4f(actorOpacity, actorOpacity, actorOpacity, actorOpacity);
            p.set_color(_paintColor);
            return true;
        } catch (err) {
            this._fallbackToCairo(err);
            return false;
        }
    }

    _queueFrame() {
        if (!this.visible || !this.area || !this.area.mapped)
            return;
        if (!this.panelDestroyed && Main.panel && !Main.panel.visible)
            return;
        if (Main.layoutManager?.primaryMonitor?.inFullscreen)
            return;
        if (this.usingGpu)
            this.area.queue_redraw();
        else
            this.area.queue_repaint();
    }

    _createGlowMaskSurface() {
        const surf = new Cairo.ImageSurface(Cairo.Format.A8, GLOW_MASK_SIZE, GLOW_MASK_SIZE);
        const cr = new Cairo.Context(surf);
        cr.translate(GLOW_MASK_HALF, GLOW_MASK_HALF);
        cr.scale(GLOW_MASK_SCALE, GLOW_MASK_SCALE);
        const grad = new Cairo.RadialGradient(0, 0, 0, 0, 0, 1);
        grad.addColorStopRGBA(0, 1, 1, 1, 1.0);
        grad.addColorStopRGBA(0.42, 1, 1, 1, 0.56);
        grad.addColorStopRGBA(1, 1, 1, 1, 0.0);
        cr.setSource(grad);
        cr.arc(0, 0, 1, 0, Math.PI * 2);
        cr.fill();
        cr.$dispose();
        surf.flush();
        return surf;
    }

    setPanelRadii(radii) {
        const changed = this._panelRadii[0] !== (radii[0] || 0)
            || this._panelRadii[1] !== (radii[1] || 0)
            || this._panelRadii[2] !== (radii[2] || 0)
            || this._panelRadii[3] !== (radii[3] || 0);
        this._panelRadii[0] = radii[0] || 0;
        this._panelRadii[1] = radii[1] || 0;
        this._panelRadii[2] = radii[2] || 0;
        this._panelRadii[3] = radii[3] || 0;
        return changed;
    }

    _ensureTick() {
        if (this.destroyed || this.tick)
            return;
        this.lastFrameTime = GLib.get_monotonic_time() / 1e6;
        this.tick = GLib.timeout_add(GLib.PRIORITY_DEFAULT, FRAME_MS, () => {
            if (this.destroyed) {
                this.tick = 0;
                return GLib.SOURCE_REMOVE;
            }
            const keepRunning = this._stepAnimation();
            if (this.visible)
                this._queueFrame();
            if (!keepRunning) {
                this.tick = 0;
                return GLib.SOURCE_REMOVE;
            }
            return GLib.SOURCE_CONTINUE;
        });
    }

    _stopTick() {
        if (this.tick) {
            GLib.source_remove(this.tick);
            this.tick = 0;
        }
    }

    markDisconnected() {
        if (this.destroyed)
            return;
        this.connected = false;
        this.enabled = false;
        this.intensity = 0;
        this.beat = false;
        this.audioBands.fill(0);
        this.onStateUpdated?.(null);
    }

    setState(state) {
        if (this.destroyed || !state || state.version !== 1 || !Array.isArray(state.colors))
            return;

        const incoming = state.colors;
        let frameChanged = false;
        if (incoming.length > 0) {
            const compareExisting = this.hasColors && incoming.length === this.colors.length;
            if (this.colors.length !== incoming.length) {
                this.colors = Array.from({length: incoming.length}, () => [0, 0, 0]);
                this.displayColors = Array.from({length: incoming.length}, () => [0, 0, 0]);
                frameChanged = true;
            }
            for (let i = 0; i < incoming.length; i++) {
                const c = incoming[i];
                const r = clamp01((Number(c.r) || 0) / 255);
                const g = clamp01((Number(c.g) || 0) / 255);
                const b = clamp01((Number(c.b) || 0) / 255);
                const slot = this.colors[i];
                if (compareExisting && !frameChanged) {
                    const delta = Math.abs(r - slot[0]) + Math.abs(g - slot[1]) + Math.abs(b - slot[2]);
                    if (delta >= 1 / 255)
                        frameChanged = true;
                }
                slot[0] = r;
                slot[1] = g;
                slot[2] = b;
            }
        }

        const levels = Array.isArray(state.audio_levels) ? state.audio_levels : null;
        const levelCount = levels ? levels.length : 0;
        if (this.audioBands.length !== levelCount) {
            this.audioBands = new Array(levelCount).fill(0);
            this.displayBands = new Array(levelCount).fill(0);
        }
        for (let i = 0; i < levelCount; i++)
            this.audioBands[i] = clamp01(Number(levels[i]) || 0);

        this.category = String(state.category || 'effect').toLowerCase();
        this.effect = String(state.effect || 'effect').toLowerCase();
        this.visualizerStyle = String(state.visualizer || this.visualizerStyle || 'Chaos');
        this.mode = this.category === 'music'
            ? this.visualizerStyle.toLowerCase()
            : this.effect;
        this.enabled = Boolean(state.enabled);
        this.panelEnabled = state.panel_enabled !== false;
        this.connected = true;
        this.intensity = clamp01(Number(state.intensity) || 0);
        this.beat = Boolean(state.beat);
        if (this.beat)
            this.beatPulse = Math.max(this.beatPulse, 1.0);

        const now = GLib.get_monotonic_time() / 1e6;
        this.lastSeen = now;
        this.hasColors = this.colors.length > 0;

        let audioActive = false;
        if (this.category === 'music') {
            audioActive = this.beat || this.intensity > 0.02;
            if (!audioActive) {
                for (let i = 0; i < this.audioBands.length; i++) {
                    if (this.audioBands[i] > 0.02) {
                        audioActive = true;
                        break;
                    }
                }
            }
        }
        if (frameChanged || audioActive)
            this.lastActivity = now;

        this.onStateUpdated?.(state);
        const wasTickRunning = Boolean(this.tick);
        const keep = this._stepAnimation();
        this._lutDirty = true;
        if (keep)
            this._ensureTick();
        if (!wasTickRunning && this.visible)
            this._queueFrame();
    }

    _stepAnimation() {
        if (this.destroyed)
            return false;
        const now = GLib.get_monotonic_time() / 1e6;
        const dt = Math.max(0.005, Math.min(0.08, now - this.lastFrameTime));
        this.lastFrameTime = now;

        const connected = this.connected && now - this.lastSeen < 1.5;
        const targetActive = connected &&
            this.enabled &&
            this.panelEnabled &&
            now - this.lastActivity < ACTIVITY_HOLD_SECONDS;

        const targetFade = targetActive ? 1.0 : 0.0;
        const fadeSpeed = targetActive ? 8.5 : 3.0;
        this.fade += (targetFade - this.fade) * Math.min(1, dt * fadeSpeed);
        if (Math.abs(targetFade - this.fade) < 0.004)
            this.fade = targetFade;

        const nextVisible = this.fade > 0.008;
        if (nextVisible !== this.visible) {
            this.visible = nextVisible;
            if (nextVisible) {
                this.area.show();
                if (!this.panelDestroyed)
                    Main.panel?.add_style_class_name(ACTIVE_PANEL_CLASS);
            } else {
                this.area.hide();
                if (!this.panelDestroyed)
                    Main.panel?.remove_style_class_name(ACTIVE_PANEL_CLASS);
            }
            this.area.get_parent()?.invalidate_paint_volume();
        }

        if (!this.visible)
            return targetActive;

        // Smooth frame transitions at 30 Hz so 20 Hz daemon snapshots glide fluidly.
        const colorRate = Math.min(1, dt * 16.0);
        if (this.displayColors.length !== this.colors.length)
            this.displayColors = this.colors.map(c => [...c]);
        let lutChanged = false;
        for (let i = 0; i < this.colors.length; i++) {
            const dst = this.displayColors[i];
            const src = this.colors[i];
            const dr = (src[0] - dst[0]) * colorRate;
            const dg = (src[1] - dst[1]) * colorRate;
            const db = (src[2] - dst[2]) * colorRate;
            if (!lutChanged && (Math.abs(dr) + Math.abs(dg) + Math.abs(db)) > 0.001)
                lutChanged = true;
            dst[0] += dr;
            dst[1] += dg;
            dst[2] += db;
        }

        if (this.displayBands.length !== this.audioBands.length)
            this.displayBands = [...this.audioBands];
        for (let i = 0; i < this.audioBands.length; i++) {
            const target = this.audioBands[i];
            const current = this.displayBands[i];
            const rate = Math.min(1, dt * (target > current ? 26.0 : 8.5));
            const db = (target - current) * rate;
            if (!lutChanged && Math.abs(db) > 0.001)
                lutChanged = true;
            this.displayBands[i] = current + db;
        }

        const intRate = Math.min(1, dt * (this.intensity > this.displayIntensity ? 24.0 : 8.0));
        this.displayIntensity += (this.intensity - this.displayIntensity) * intRate;
        this.beatPulse *= Math.exp(-dt * 6.5);
        if (lutChanged)
            this._lutDirty = true;
        return true;
    }

    representativeColor() {
        let best = null;
        let bestScore = 0;
        for (const c of this.colors) {
            const peak = Math.max(c[0], c[1], c[2]);
            if (peak > bestScore) {
                bestScore = peak;
                best = c;
            }
        }
        if (!best || bestScore < 0.05)
            return null;
        // Clamp minimum brightness so the panel icon is never dark-on-dark.
        const scale = bestScore < 0.72 ? 0.72 / bestScore : 1.0;
        return [
            clamp01(best[0] * scale * 0.8 + 0.2),
            clamp01(best[1] * scale * 0.8 + 0.2),
            clamp01(best[2] * scale * 0.8 + 0.2),
        ];
    }

    _sampleColorInto(position, out) {
        const colors = this.displayColors;
        const len = colors.length;
        if (!len) {
            out[0] = 0;
            out[1] = 0;
            out[2] = 0;
            return out;
        }
        const scaled = clamp01(position) * (len - 1);
        const left = scaled | 0;
        const right = left + 1 < len ? left + 1 : left;
        const blend = scaled - left;
        const inv = 1 - blend;
        const l = colors[left];
        const r = colors[right];
        out[0] = l[0] * inv + r[0] * blend;
        out[1] = l[1] * inv + r[1] * blend;
        out[2] = l[2] * inv + r[2] * blend;
        return out;
    }

    _audioAt(position) {
        const len = this.displayBands.length;
        if (!len)
            return this.displayIntensity * 0.35;
        const scaled = clamp01(position) * (len - 1);
        const left = scaled | 0;
        const right = left + 1 < len ? left + 1 : left;
        const blend = scaled - left;
        return this.displayBands[left] * (1 - blend) + this.displayBands[right] * blend;
    }

    _glowEllipse(cr, x, y, rx, ry, r, g, b, alpha) {
        const a = clamp01(alpha);
        if (a <= 0.004 || rx <= 1 || ry <= 1 || !this._glowMask)
            return;
        cr.save();
        cr.translate(x, y);
        cr.scale(rx / GLOW_MASK_SCALE, ry / GLOW_MASK_SCALE);
        cr.setSourceRGBA(r, g, b, a);
        cr.maskSurface(this._glowMask, -GLOW_MASK_HALF, -GLOW_MASK_HALF);
        cr.restore();
    }

    _drawColorMist(cr, w, h, t, music, fade) {
        const mode = this.mode;
        const count = mode === 'chaos' ? 22
            : mode === 'chaos2' ? 26
            : mode === 'silk' ? 18
            : mode === 'horizon' ? 16
            : mode === 'warp' ? 24
            : 24;
        const col = this._rgbScratch;

        for (let i = 0; i < count; i++) {
            const u = i / Math.max(1, count - 1);
            const audio = music ? this._audioAt(u) : 0;
            this._sampleColorInto(u, col);
            const peak = Math.max(col[0], col[1], col[2]);
            if (!music && peak < 0.015)
                continue;

            let x = u * w;
            let y = h * 0.5;
            let rx = (w / count) * (music ? 2.1 + audio * 2.2 : 1.75 + peak * 0.75);
            let ry = h * (music ? 1.05 + audio * 1.45 + this.beatPulse * 0.45 : 1.15 + peak * 0.5);
            let alpha = (music ? 0.14 + audio * 0.52 + this.beatPulse * 0.14 : 0.24 + peak * 0.48) * fade;

            if (music && mode === 'chaos') {
                x += Math.sin(t * (1.45 + i * 0.04) + i * 5.9) * (w / count) * (0.45 + audio * 1.2);
                y += Math.sin(t * 2.3 + i * 4.3) * h * (0.14 + audio * 0.36);
                rx *= 0.85 + 0.35 * Math.abs(Math.sin(t * 2.6 + i * 3.1));
                alpha *= 0.85 + audio * 0.75;
            } else if (music && mode === 'chaos2') {
                const layer = i & 1;
                x += Math.sin(t * (1.05 + layer * 1.35) + i * 2.7) * (w / count) * (0.65 + audio * 0.8);
                y = h * (layer ? 0.42 : 0.68) + Math.sin(t * 2.9 + i * 1.7) * h * (0.12 + audio * 0.25);
                rx *= layer ? 0.9 : 1.25;
                alpha *= layer ? 0.72 : 0.58;
            } else if (music && mode === 'silk') {
                x += Math.sin(t * 0.7 + u * 8.5) * (w * 0.018);
                y += Math.sin(u * 9.5 - t * 1.5) * h * (0.16 + audio * 0.34);
                rx *= 1.35;
                alpha *= 0.82 + audio * 0.5;
            } else if (music && mode === 'horizon') {
                x += Math.sin(t * 0.4 + u * 3.6) * (w * 0.012);
                y = h * 0.74 - audio * h * 0.24;
                rx *= 1.55;
                ry *= 0.9 + audio * 0.8;
                alpha *= 0.85 + audio * 0.45;
            } else if (music && mode === 'warp') {
                const travel = (u + t * (0.09 + audio * 0.24 + this.beatPulse * 0.08)) % 1;
                x = travel * w;
                y += Math.sin(i * 1.9 + t * 2.2) * h * (0.14 + audio * 0.28);
                rx *= 1.1 + (1 - travel) * 0.9;
                ry *= 0.75;
                alpha *= 0.72 + audio * 0.85;
            } else {
                // Non-music effects & typing bursts follow the exact spatial keyboard frame.
                x += Math.sin(t * 0.45 + u * 5.0) * (w * 0.005);
                y += Math.sin(t * 0.65 + u * 6.0) * (h * 0.06);
            }

            this._glowEllipse(cr, x, y, rx, ry, col[0], col[1], col[2], alpha);
        }
    }

    _drawSpectrumPillars(cr, w, h, fade) {
        const pillars = 48;
        const step = w / pillars;
        const col = this._rgbScratch;
        for (let i = 0; i < pillars; i++) {
            const u = (i + 0.5) / pillars;
            const audio = this._audioAt(u);
            if (audio <= 0.015)
                continue;
            this._sampleColorInto(u, col);
            const barH = Math.max(3, h * (0.22 + audio * 0.88 + this.beatPulse * 0.16));
            const x = u * w;
            this._glowEllipse(cr, x, h - barH * 0.25, step * 0.92, barH * 0.9, col[0], col[1], col[2], (0.22 + audio * 0.55) * fade);
        }
    }

    _drawHorizonCurtains(cr, w, h, t, fade) {
        const curtains = 32;
        const col = this._rgbScratch;
        for (let i = 0; i < curtains; i++) {
            const u = (i + 0.5) / curtains;
            const audio = this._audioAt(u);
            const shimmer = 0.65 + 0.35 * Math.sin(t * 2.4 + u * 19.0);
            this._sampleColorInto(u, col);
            const x = u * w;
            const rx = (w / curtains) * (1.2 + audio * 0.8);
            const ry = h * (0.55 + audio * 1.15);
            this._glowEllipse(cr, x, h * 0.76, rx, ry, col[0], col[1], col[2], (0.14 + audio * 0.58) * shimmer * fade);
        }
    }

    _buildHorizontalGradient(w, alphaFn) {
        const grad = new Cairo.LinearGradient(0, 0, w, 0);
        const col = this._rgbScratch;
        for (let s = 0; s <= WAVE_GRADIENT_STOPS; s++) {
            const u = s / WAVE_GRADIENT_STOPS;
            this._sampleColorInto(u, col);
            grad.addColorStopRGBA(u, col[0], col[1], col[2], clamp01(alphaFn(u, col)));
        }
        return grad;
    }

    _drawMusicWaves(cr, w, h, t, fade) {
        const layers = this.mode === 'silk' ? 3 : 2;
        const step = Math.max(8, Math.round(w / 140));
        const points = Math.ceil(w / step) + 1;
        if (!this._waveAudioCache || this._waveAudioCache.length < points)
            this._waveAudioCache = new Float32Array(points);

        for (let i = 0; i < points; i++) {
            const x = Math.min(w, i * step);
            this._waveAudioCache[i] = this._audioAt(x / Math.max(1, w));
        }

        const grad = this._buildHorizontalGradient(
            w,
            u => (0.28 + this._audioAt(u) * 0.62) * fade
        );
        cr.setLineWidth(this.mode === 'silk' ? 1.5 : 1.15);
        cr.setLineCap(Cairo.LineCap.ROUND);
        cr.setLineJoin(Cairo.LineJoin.ROUND);
        cr.setSource(grad);

        const phase = this.mode === 'horizon' ? t * 1.2 : t * 2.0;
        const freq = this.mode === 'horizon' ? 16 : 22;
        const ampScale = this.mode === 'silk' ? 0.56 : 0.48;
        const invW = 1 / Math.max(1, w);

        for (let layer = 0; layer < layers; layer++) {
            const center = h * (0.52 + (layer - (layers - 1) / 2) * 0.12);
            const layerShift = layer * 0.85 - phase;
            for (let i = 0; i < points; i++) {
                const x = Math.min(w, i * step);
                const u = x * invW;
                const audio = this._waveAudioCache[i];
                const amp = 1.0 + audio * (h * ampScale) + this.beatPulse * h * 0.12;
                const y = center + Math.sin(u * freq + layerShift) * amp;
                if (i === 0)
                    cr.moveTo(x, y);
                else
                    cr.lineTo(x, y);
            }
            cr.stroke();
        }
    }

    _drawWarpTrails(cr, w, h, t, fade) {
        const col = this._rgbScratch;
        cr.setLineCap(Cairo.LineCap.ROUND);
        for (let i = 0; i < 28; i++) {
            const seed = i / 28;
            const audioSeed = this._audioAt(seed);
            const u = (seed + t * (0.06 + audioSeed * 0.22 + this.beatPulse * 0.08)) % 1;
            const band = this._audioAt(u);
            const centerY = h * 0.5;
            const spread = h * (0.1 + (1 - seed) * 0.34);
            const y = centerY + Math.sin(i * 2.1 + t * 2.2) * spread;
            const length = w * (0.014 + band * 0.055 + this.beatPulse * 0.02);
            this._sampleColorInto(u, col);
            cr.setSourceRGBA(col[0], col[1], col[2], clamp01((0.26 + band * 0.65) * fade));
            cr.setLineWidth(0.9 + band * 1.4);
            cr.moveTo(u * w, y);
            cr.lineTo(Math.min(w, u * w + length), centerY + (y - centerY) * 0.48);
            cr.stroke();
        }
    }

    _drawBottomEdgeGlow(cr, w, h, music, fade) {
        const grad = new Cairo.LinearGradient(0, 0, w, 0);
        const col = this._rgbScratch;
        for (let s = 0; s <= EDGE_GLOW_STOPS; s++) {
            const u = s / EDGE_GLOW_STOPS;
            this._sampleColorInto(u, col);
            const peak = Math.max(col[0], col[1], col[2]);
            const level = music ? this._audioAt(u) : peak;
            const alpha = level <= 0.02 ? 0 : (0.14 + level * 0.46) * fade;
            grad.addColorStopRGBA(u, col[0], col[1], col[2], clamp01(alpha));
        }
        cr.setSource(grad);
        cr.rectangle(0, h - 1.6, w, 1.6);
        cr.fill();
    }

    _clipPanelShape(cr, w, h) {
        const maxR = Math.min(w * 0.5, h * 0.5);
        const rtl = Math.min(this._panelRadii[0], maxR);
        const rtr = Math.min(this._panelRadii[1], maxR);
        const rbr = Math.min(this._panelRadii[2], maxR);
        const rbl = Math.min(this._panelRadii[3], maxR);
        if (rtl <= 0 && rtr <= 0 && rbr <= 0 && rbl <= 0)
            return;
        cr.newSubPath();
        cr.arc(w - rtr, rtr, rtr, -Math.PI / 2, 0);
        cr.arc(w - rbr, h - rbr, rbr, 0, Math.PI / 2);
        cr.arc(rbl, h - rbl, rbl, Math.PI / 2, Math.PI);
        cr.arc(rtl, rtl, rtl, Math.PI, (Math.PI * 3) / 2);
        cr.closePath();
        cr.clip();
    }

    _paint() {
        if (this.destroyed || !this.visible)
            return;

        const cr = this.area.get_context();
        const [w, h] = this.area.get_surface_size();
        if (!w || !h) {
            cr.$dispose();
            return;
        }

        const t = GLib.get_monotonic_time() / 1e6 - this.started;
        const music = this.category === 'music';
        const fade = this.fade;

        cr.save();
        this._clipPanelShape(cr, w, h);

        // Dark luminous glass backing keeps white panel clock/icons crisp over vibrant plumes.
        cr.setSourceRGBA(0.014, 0.018, 0.032, (0.74 + this.beatPulse * 0.08) * fade);
        cr.paint();

        cr.setOperator(Cairo.Operator.ADD);
        this._drawColorMist(cr, w, h, t, music, fade);
        if (music) {
            if (this.mode === 'warp')
                this._drawWarpTrails(cr, w, h, t, fade);
            else if (this.mode === 'chaos2')
                this._drawSpectrumPillars(cr, w, h, fade);
            else if (this.mode === 'horizon') {
                this._drawHorizonCurtains(cr, w, h, t, fade);
                this._drawMusicWaves(cr, w, h, t, fade);
            } else {
                this._drawMusicWaves(cr, w, h, t, fade);
            }
        }
        this._drawBottomEdgeGlow(cr, w, h, music, fade);

        cr.restore();
        cr.$dispose();
    }

    destroy() {
        this.destroyed = true;
        this._stopTick();
        if (this.repaintId && this.area)
            this.area.disconnect(this.repaintId);
        if (this.mappedId && this.area)
            this.area.disconnect(this.mappedId);
        if (this.areaDestroyId && this.area)
            this.area.disconnect(this.areaDestroyId);
        if (this.panelDestroyId && !this.panelDestroyed) {
            try {
                Main.panel?.disconnect(this.panelDestroyId);
            } catch (_) {
                // Panel already disposed.
            }
        }
        this.repaintId = 0;
        this.mappedId = 0;
        this.areaDestroyId = 0;
        this.panelDestroyId = 0;
        if (!this.panelDestroyed)
            Main.panel?.remove_style_class_name(ACTIVE_PANEL_CLASS);
        if (this._gpuEffect && this.area) {
            try {
                this.area.remove_effect(this._gpuEffect);
            } catch (_) {
                // Actor already disposed.
            }
        }
        this.area?.destroy();
        this.area = null;
        this._gpuEffect = null;
        this._gpuPipeline = null;
        this._lutTex = null;
        this._gpuCtx = null;
        this._gpuLocs = null;
        this._lutBytes = null;
        this._glowMask = null;
        this._waveAudioCache = null;
    }
}

export default class Ak820VisualizerExtension extends Extension {
    enable() {
        this._destroyed = false;
        this._cancellable = new Gio.Cancellable();
        this._encoder = new TextEncoder();
        this._decoder = new TextDecoder();
        this._socketAddress = null;
        this._socketClient = null;
        this._conn = null;
        this._output = null;
        this._input = null;
        this._connecting = false;
        this._inFlight = false;
        this._requestQueue = [];
        this._retryAt = 0;
        this._lastPollAt = 0;
        this._reportedClient = false;
        this._signals = [];
        this._syncLaterId = 0;
        this._panelSignalsSetup = false;
        this._lastStatusText = null;
        this._lastToggleState = null;
        this._lastVisualizer = null;
        this._lastIconOpacity = null;
        this._lastIconStyle = undefined;
        this._lastGeom = null;

        this._view = new PanelVisualizerView(state => this._onStateUpdated(state));

        // Main.panel overrides vfunc_allocate and ignores extra children, so mount a
        // zero-footprint FixedLayout Clutter actor in panelBox right behind Main.panel.
        this._backdrop = new Clutter.Actor({
            name: 'ak820-panel-backdrop',
            reactive: false,
            width: 0,
            height: 0,
            clip_to_allocation: false,
            layout_manager: new Clutter.FixedLayout(),
        });
        this._connectSignal(this._backdrop, 'destroy', () => {
            this._backdrop = null;
        });
        this._backdrop.add_child(this._view.area);

        const panelBox = Main.layoutManager.panelBox;
        const panelIndex = panelBox.get_children().indexOf(Main.panel);
        panelBox.insert_child_at_index(this._backdrop, panelIndex >= 0 ? panelIndex : 0);

        this._connectGeometrySignals();
        this._syncPanelGeometry();

        this._buildIndicator();

        this._pollId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, STATE_MS, () => {
            if (this._destroyed)
                return GLib.SOURCE_REMOVE;
            this._poll();
            return GLib.SOURCE_CONTINUE;
        });
        this._sendCommand({type: 'VisualizerClient', payload: {enabled: true}});
    }

    _buildIndicator() {
        this._item = new PanelMenu.Button(0.0, 'AK820 Keyboard Visualizer', false);
        this._item.accessible_name = 'AK820 Keyboard Visualizer';
        this._icon = new St.Icon({
            icon_name: 'input-keyboard-symbolic',
            style_class: 'system-status-icon',
        });
        this._item.add_child(this._icon);

        this._statusItem = new PopupMenu.PopupMenuItem('AK820 Max · Connecting…', {
            reactive: false,
            can_focus: false,
        });
        this._statusItem.label.add_style_class_name('ak820-status-label');
        this._item.menu.addMenuItem(this._statusItem);

        this._toggleItem = new PopupMenu.PopupSwitchMenuItem('Top Bar Visualizer', true);
        this._toggleId = this._toggleItem.connect('toggled', (_item, state) => {
            this._sendCommand({type: 'SetVisualizerEnabled', payload: {enabled: Boolean(state)}});
            if (this._view) {
                this._view.panelEnabled = Boolean(state);
                if (state)
                    this._view.lastActivity = GLib.get_monotonic_time() / 1e6;
                if (this._view._stepAnimation())
                    this._view._ensureTick();
                this._view._queueFrame();
            }
        });
        this._item.menu.addMenuItem(this._toggleItem);

        this._styleSubmenu = new PopupMenu.PopupSubMenuMenuItem('Visualizer Style');
        this._styleItems = new Map();
        for (const styleName of VISUALIZER_STYLES) {
            const entry = new PopupMenu.PopupMenuItem(styleName);
            entry.connect('activate', () => {
                this._sendCommand({type: 'SetVisualizerMode', payload: {mode: styleName}});
                this._updateStyleOrnaments(styleName);
            });
            this._styleSubmenu.menu.addMenuItem(entry);
            this._styleItems.set(styleName.toLowerCase(), entry);
        }
        this._updateStyleOrnaments('Chaos');
        this._item.menu.addMenuItem(this._styleSubmenu);

        this._item.menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());

        const openStudioItem = new PopupMenu.PopupMenuItem('Open AK820 Max Studio');
        openStudioItem.connect('activate', () => this._openStudio());
        this._item.menu.addMenuItem(openStudioItem);

        Main.panel.addToStatusArea(UUID, this._item, 0, 'right');
    }

    _updateStyleOrnaments(activeStyle) {
        if (!this._styleItems)
            return;
        const normalized = String(activeStyle || 'Chaos').toLowerCase();
        for (const [key, item] of this._styleItems.entries()) {
            item.setOrnament(
                key === normalized ? PopupMenu.Ornament.DOT : PopupMenu.Ornament.NONE
            );
        }
    }

    _openStudio() {
        try {
            const app = Shell.AppSystem.get_default().lookup_app('ajazz-ak820-max.desktop');
            if (app) {
                app.activate();
                return;
            }
        } catch (_) {
            // Fall back to direct binary launch below.
        }
        try {
            Gio.Subprocess.new(['ak820-gui'], Gio.SubprocessFlags.NONE);
        } catch (_) {
            // Ignore launch failures when binary is absent from PATH.
        }
    }

    _connectSignal(actor, signal, handler) {
        if (!actor)
            return;
        const id = actor.connect(signal, handler);
        this._signals.push({actor, id});
    }

    _connectGeometrySignals() {
        if (this._panelSignalsSetup)
            return;
        this._panelSignalsSetup = true;
        const panel = Main.panel;
        const panelBox = Main.layoutManager.panelBox;
        for (const sig of [
            'notify::allocation',
            'notify::size',
            'notify::position',
            'notify::translation-x',
            'notify::translation-y',
            'notify::opacity',
            'notify::visible',
            'style-changed',
        ]) {
            this._connectSignal(panel, sig, () => this._queueSyncGeometry());
        }
        this._connectSignal(panelBox, 'notify::size', () => this._queueSyncGeometry());
        this._connectSignal(panelBox, 'notify::position', () => this._queueSyncGeometry());
        this._connectSignal(panelBox, 'child-added', () => this._queueSyncGeometry());
        this._connectSignal(panelBox, 'child-removed', () => this._queueSyncGeometry());
    }

    _queueSyncGeometry() {
        if (this._destroyed || this._syncLaterId)
            return;
        const laters = global.compositor?.get_laters?.();
        if (laters) {
            this._syncLaterId = laters.add(Meta.LaterType.BEFORE_REDRAW, () => {
                this._syncLaterId = 0;
                this._syncPanelGeometry();
                return GLib.SOURCE_REMOVE;
            });
            this._syncLaterType = 'later';
        } else {
            this._syncLaterId = GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
                this._syncLaterId = 0;
                this._syncPanelGeometry();
                return GLib.SOURCE_REMOVE;
            });
            this._syncLaterType = 'idle';
        }
    }

    _syncPanelGeometry() {
        if (this._destroyed || !this._view?.area || !this._backdrop || !Main.panel || this._view.panelDestroyed)
            return;
        if (!this._backdrop.get_stage() || !Main.panel.get_stage())
            return;
        const panelBox = Main.layoutManager.panelBox;
        if (!panelBox)
            return;
        if (this._backdrop.get_parent() === panelBox &&
            Main.panel.get_parent() === panelBox &&
            this._backdrop.get_next_sibling() !== Main.panel) {
            panelBox.set_child_below_sibling(this._backdrop, Main.panel);
        }

        const box = Main.panel.get_allocation_box();
        const allocW = Math.round(box.x2 - box.x1);
        const allocH = Math.round(box.y2 - box.y1);
        const width = Math.max(1, allocW > 0 ? allocW : Math.round(Main.panel.width));
        const height = Math.max(1, allocH > 0 ? allocH : Math.round(Main.panel.height));
        const x = Math.round(allocW > 0 ? box.x1 : (Main.panel.x || 0));
        const y = Math.round(allocH > 0 ? box.y1 : (Main.panel.y || 0));
        const tx = Main.panel.translation_x;
        const ty = Main.panel.translation_y;
        const opacity = Main.panel.visible ? Main.panel.opacity : 0;

        let radiiChanged = false;
        try {
            const themeNode = Main.panel.get_theme_node();
            radiiChanged = this._view.setPanelRadii([
                themeNode.get_border_radius(St.Corner.TOPLEFT),
                themeNode.get_border_radius(St.Corner.TOPRIGHT),
                themeNode.get_border_radius(St.Corner.BOTTOMRIGHT),
                themeNode.get_border_radius(St.Corner.BOTTOMLEFT),
            ]);
        } catch (_) {
            radiiChanged = this._view.setPanelRadii([0, 0, 0, 0]);
        }
        if (radiiChanged && this._view.visible)
            this._view._queueFrame();

        const prev = this._lastGeom;
        if (prev &&
            prev.x === x &&
            prev.y === y &&
            prev.width === width &&
            prev.height === height &&
            prev.tx === tx &&
            prev.ty === ty &&
            prev.opacity === opacity) {
            return;
        }
        this._lastGeom = {x, y, width, height, tx, ty, opacity};

        this._view.area.set_position(x, y);
        this._view.area.set_size(width, height);
        this._backdrop.translation_x = tx;
        this._backdrop.translation_y = ty;
        this._backdrop.opacity = opacity;
        this._backdrop.invalidate_paint_volume();
    }

    _onStateUpdated(state) {
        if (this._destroyed)
            return;
        if (this._statusItem) {
            const nextLabel = formatModeLabel(state);
            if (nextLabel !== this._lastStatusText) {
                this._lastStatusText = nextLabel;
                this._statusItem.label.text = nextLabel;
            }
        }

        if (state) {
            if (this._toggleItem) {
                const desired = state.panel_enabled !== false;
                if (this._lastToggleState !== desired && this._toggleItem.state !== desired) {
                    if (this._toggleId)
                        this._toggleItem.block_signal_handler(this._toggleId);
                    this._toggleItem.setToggleState(desired);
                    if (this._toggleId)
                        this._toggleItem.unblock_signal_handler(this._toggleId);
                }
                this._lastToggleState = desired;
            }
            if (state.visualizer && state.visualizer !== this._lastVisualizer) {
                this._lastVisualizer = state.visualizer;
                this._updateStyleOrnaments(state.visualizer);
            }
        }

        if (!this._icon || !this._view)
            return;

        let nextOpacity = 255;
        let nextStyle = null;
        if (!state) {
            nextOpacity = 135;
        } else if (!state.enabled || state.panel_enabled === false) {
            nextOpacity = 185;
        } else {
            const accent = this._view.representativeColor();
            if (accent) {
                nextStyle = `color: rgb(${Math.round(accent[0] * 255)}, ${Math.round(accent[1] * 255)}, ${Math.round(accent[2] * 255)});`;
            }
        }

        if (this._lastIconOpacity !== nextOpacity) {
            this._lastIconOpacity = nextOpacity;
            this._icon.opacity = nextOpacity;
        }
        if (this._lastIconStyle !== nextStyle) {
            this._lastIconStyle = nextStyle;
            this._icon.set_style(nextStyle);
        }
    }

    _socketPath() {
        const runtime = GLib.getenv('XDG_RUNTIME_DIR');
        return runtime ? `${runtime}/ajazz-ak820.sock` : `/tmp/ajazz-ak820-${GLib.get_user_id()}.sock`;
    }

    _closeConnection() {
        try {
            this._conn?.close(null);
        } catch (_) {
            // Ignore close errors during teardown.
        }
        this._conn = null;
        this._output = null;
        this._input = null;
        this._inFlight = false;
        this._reportedClient = false;
        this._requestQueue = [];
    }

    _ensureConnected(onReady) {
        if (this._destroyed)
            return;
        if (this._conn && !this._conn.is_closed()) {
            onReady(true);
            return;
        }
        const now = GLib.get_monotonic_time() / 1e6;
        if (this._connecting || now < this._retryAt) {
            onReady(false);
            return;
        }

        this._connecting = true;
        if (!this._socketAddress)
            this._socketAddress = new Gio.UnixSocketAddress({path: this._socketPath()});
        if (!this._socketClient)
            this._socketClient = new Gio.SocketClient();
        this._socketClient.connect_async(this._socketAddress, this._cancellable, (source, result) => {
            this._connecting = false;
            if (this._destroyed)
                return;
            try {
                const conn = source.connect_finish(result);
                this._conn = conn;
                this._output = conn.get_output_stream();
                this._input = new Gio.DataInputStream({base_stream: conn.get_input_stream()});
                this._retryAt = 0;
                onReady(true);
            } catch (_) {
                this._retryAt = (GLib.get_monotonic_time() / 1e6) + RECONNECT_BACKOFF_SECONDS;
                this._view?.markDisconnected();
                onReady(false);
            }
        });
    }

    _sendCommand(request, callback = null) {
        if (this._destroyed)
            return;
        if (this._requestQueue.length > 8)
            this._requestQueue.shift();
        this._requestQueue.push({request, callback});
        this._drainQueue();
    }

    _drainQueue() {
        if (this._destroyed || this._inFlight || !this._requestQueue.length)
            return;
        this._ensureConnected(ok => {
            if (!ok || this._destroyed || this._inFlight || !this._requestQueue.length)
                return;
            const next = this._requestQueue.shift();
            this._dispatchOnConn(next.request, next.callback);
        });
    }

    _dispatchOnConn(request, callback) {
        if (!this._output || !this._input) {
            callback?.(null);
            return;
        }
        this._inFlight = true;
        const bytes = request === null
            ? GET_LIGHTING_STATE_BYTES
            : SHARED_ENCODER.encode(`${JSON.stringify(request)}\n`);
        this._output.write_all_async(bytes, GLib.PRIORITY_DEFAULT, this._cancellable, (out, writeRes) => {
            if (this._destroyed)
                return;
            try {
                out.write_all_finish(writeRes);
            } catch (_) {
                this._closeConnection();
                this._retryAt = (GLib.get_monotonic_time() / 1e6) + RECONNECT_BACKOFF_SECONDS;
                this._view?.markDisconnected();
                callback?.(null);
                return;
            }

            this._input.read_line_async(GLib.PRIORITY_DEFAULT, this._cancellable, (stream, readRes) => {
                if (this._destroyed)
                    return;
                let parsed = null;
                try {
                    const [line] = stream.read_line_finish(readRes);
                    if (!line)
                        throw new Error('EOF');
                    parsed = JSON.parse(SHARED_DECODER.decode(line));
                } catch (_) {
                    this._closeConnection();
                    this._retryAt = (GLib.get_monotonic_time() / 1e6) + RECONNECT_BACKOFF_SECONDS;
                    this._view?.markDisconnected();
                    callback?.(null);
                    return;
                }
                this._inFlight = false;
                callback?.(parsed);
                this._drainQueue();
            });
        });
    }

    _poll() {
        if (this._destroyed || this._inFlight || this._connecting)
            return;
        const nowMs = GLib.get_monotonic_time() / 1000;
        const nowSec = nowMs / 1000;
        if (nowSec < this._retryAt)
            return;
        const view = this._view;
        const intervalMs = view && !view.panelEnabled
            ? DISABLED_POLL_MS
            : (view && view.connected && view.category !== 'music' && !view.enabled)
                ? IDLE_OFF_POLL_MS
                : STATE_MS;
        if (nowMs - this._lastPollAt < intervalMs)
            return;
        this._lastPollAt = nowMs;

        const hasPollQueued = this._requestQueue.some(item => item.request === null || item.request.type === 'GetLightingState');
        if (hasPollQueued)
            return;
        this._sendCommand(null, response => {
            if (this._destroyed)
                return;
            if (response?.status === 'LightingState') {
                this._view?.setState(response.data);
                if (!response.data.client_enabled && !this._reportedClient) {
                    this._reportedClient = true;
                    this._sendCommand({type: 'VisualizerClient', payload: {enabled: true}});
                } else if (response.data.client_enabled) {
                    this._reportedClient = false;
                }
            }
        });
    }

    disable() {
        this._destroyed = true;
        if (this._pollId) {
            GLib.source_remove(this._pollId);
            this._pollId = 0;
        }
        if (this._syncLaterId) {
            if (this._syncLaterType === 'later')
                global.compositor?.get_laters?.()?.remove(this._syncLaterId);
            else
                GLib.source_remove(this._syncLaterId);
            this._syncLaterId = 0;
        }

        for (const {actor, id} of this._signals) {
            try {
                actor.disconnect(id);
            } catch (_) {
                // Actor may already be disposed during Shell shutdown.
            }
        }
        this._signals = [];

        this._cancellable?.cancel();
        this._closeConnection();

        // Notify daemon best-effort with a short timeout without holding main loop.
        try {
            const client = new Gio.SocketClient();
            client.set_timeout(1);
            const addr = this._socketAddress || new Gio.UnixSocketAddress({path: this._socketPath()});
            const conn = client.connect(addr, null);
            conn.get_output_stream().write_all(
                SHARED_ENCODER.encode('{"type":"VisualizerClient","payload":{"enabled":false}}\n'),
                null
            );
            conn.close(null);
        } catch (_) {
            // Daemon may already be stopped.
        }

        if (!this._view?.panelDestroyed)
            Main.panel?.remove_style_class_name(ACTIVE_PANEL_CLASS);
        this._view?.destroy();
        this._view = null;
        this._backdrop?.destroy();
        this._backdrop = null;
        this._item?.destroy();
        this._item = null;
        this._icon = null;
        this._statusItem = null;
        this._toggleItem = null;
        this._styleSubmenu = null;
        this._styleItems = null;
        this._socketClient = null;
        this._cancellable = null;
    }
}
