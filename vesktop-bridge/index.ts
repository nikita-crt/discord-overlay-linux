/*
 * Vencord UserPlugin: BunnyOverlayBridge
 * Connects Vesktop/Vencord with Bunny Overlay (voice + live cameras + auto-sync FPS/resolution).
 * No OAuth2, no client_secret, 100% local.
 */

import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { findStoreLazy } from "@webpack";
import { ChannelStore, FluxDispatcher, SelectedChannelStore, UserStore } from "@webpack/common";

const settings = definePluginSettings({
    port: {
        type: OptionType.NUMBER,
        description: "Local HTTP bridge port used by Bunny Overlay",
        default: 17420,
    },
});

const VoiceStateStore = findStoreLazy("VoiceStateStore");
const PopoutWindowStore = findStoreLazy("PopoutWindowStore");

interface BridgeUser {
    id: string;
    display_name: string;
    username: string;
    avatar_hash: string | null;
    speaking: boolean;
    muted: boolean;
    deafened: boolean;
    camera_on: boolean;
}

interface CameraConfig {
    fps: number;
    capture_width: number;
    capture_height: number;
    quality: number;
    show_cameras: boolean;
    max_cameras: number;
}

let camCfg: CameraConfig = {
    fps: 15,
    capture_width: 320,
    capture_height: 180,
    quality: 0.78,
    show_cameras: true,
    max_cameras: 3,
};

const speakingUsers = new Set<string>();
const lastSpokeAt = new Map<string, number>();
let currentEffectiveFps = 15;
const sendingFrame = new Map<string, number>();
let stateTimer: number | null = null;
let frameTimer: number | null = null;
let configTimer: number | null = null;
let lastPayload = "";
let lastParticipants: BridgeUser[] = [];
let overlayOnline = false;
let canvas: HTMLCanvasElement | null = null;
let ctx: CanvasRenderingContext2D | null = null;

function baseUrl() {
    const port = Number(settings.store.port) || 17420;
    return `http://127.0.0.1:${port}`;
}

function ensureCanvas() {
    if (!canvas) {
        canvas = document.createElement("canvas");
        canvas.width = camCfg.capture_width;
        canvas.height = camCfg.capture_height;
        ctx = canvas.getContext("2d");
    }
}

function effectiveFpsFor(activeCamCount: number): number {
    const base = Math.max(1, camCfg.fps);
    if (activeCamCount >= 4) return Math.min(base, 10);
    return base;
}

function restartFrameTimer(fpsOverride?: number) {
    if (frameTimer !== null) {
        clearInterval(frameTimer);
        frameTimer = null;
    }
    const fps = Math.max(1, fpsOverride ?? camCfg.fps);
    currentEffectiveFps = fps;
    const intervalMs = Math.max(16, Math.round(1000 / fps));
    frameTimer = window.setInterval(captureAndSendFrames, intervalMs);
}

async function syncConfig() {
    try {
        const resp = await fetch(`${baseUrl()}/config`);
        if (!resp.ok) {
            overlayOnline = false;
            return;
        }
        const wasOffline = !overlayOnline;
        overlayOnline = true;
        const next: Partial<CameraConfig> = await resp.json();
        const fpsChanged = next.fps && next.fps !== camCfg.fps;
        const sizeChanged =
            (next.capture_width && next.capture_width !== camCfg.capture_width) ||
            (next.capture_height && next.capture_height !== camCfg.capture_height);

        camCfg = { ...camCfg, ...next };
        if (sizeChanged && canvas) {
            canvas.width = camCfg.capture_width;
            canvas.height = camCfg.capture_height;
        }
        if (fpsChanged) {
            restartFrameTimer();
        }
        if (wasOffline) {
            sendState(true);
        }
    } catch {
        overlayOnline = false;
    }
}

function buildPayload() {
    const channelId = SelectedChannelStore.getVoiceChannelId();
    if (!channelId) {
        lastParticipants = [];
        return { channel_name: null, participants: [] };
    }

    const channel = ChannelStore.getChannel(channelId);
    const states = VoiceStateStore.getVoiceStatesForChannel(channelId) ?? {};

    const participants: BridgeUser[] = Object.values(states).map((vs: any) => {
        const user = UserStore.getUser(vs.userId);
        return {
            id: String(vs.userId),
            display_name: String(user?.globalName || user?.username || vs.userId),
            username: String(user?.username || ""),
            avatar_hash: user?.avatar ?? null,
            speaking: speakingUsers.has(String(vs.userId)),
            muted: Boolean(vs.selfMute || vs.mute),
            deafened: Boolean(vs.selfDeaf || vs.deaf),
            camera_on: Boolean(vs.selfVideo),
        };
    });

    lastParticipants = participants;
    return {
        channel_name: channel?.name ?? null,
        participants,
    };
}

function sendState(force = false) {
    if (!overlayOnline) return;
    const json = JSON.stringify(buildPayload());
    if (!force && json === lastPayload) return;
    lastPayload = json;

    fetch(`${baseUrl()}/state`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: json,
    }).catch(() => {});
}

function isScreenShareVideo(video: HTMLVideoElement): boolean {
    const key = Object.keys(video).find(
        k => k.startsWith("__reactFiber$") || k.startsWith("__reactInternalInstance$")
    );
    if (!key) return false;

    let fiber: any = (video as any)[key];
    for (let i = 0; i < 12 && fiber; i++) {
        const p = fiber.memoizedProps;
        if (p) {
            // Stop once we hit the individual user camera tile
            if (p.participant?.type === 0 || (p.user?.id && !p.stream && p.streamType !== "screen")) {
                return false;
            }
            if (p.stream?.streamType === "screen" || p.streamType === "screen") return true;
            if (p.participant?.type === 1 || p.isApplicationStream === true) return true;
        }
        fiber = fiber.return;
    }
    return false;
}

function getUserIdFromReactFiber(video: HTMLVideoElement, activeCamUsers: BridgeUser[]): string | null {
    const validIds = new Set(activeCamUsers.map(u => u.id));
    const key = Object.keys(video).find(
        k => k.startsWith("__reactFiber$") || k.startsWith("__reactInternalInstance$")
    );
    if (!key) return null;

    let fiber: any = (video as any)[key];
    for (let i = 0; i < 25 && fiber; i++) {
        const p = fiber.memoizedProps;
        if (p) {
            const candidate =
                p.user?.id ??
                p.participant?.user?.id ??
                p.userId ??
                p.participantId;
            if (candidate != null) {
                const s = String(candidate);
                if (validIds.has(s)) return s;
            }
        }
        fiber = fiber.return;
    }
    return null;
}

function matchVideoToUserId(video: HTMLVideoElement, activeCamUsers: BridgeUser[]): string | null {
    // 1. Most reliable: read the exact Discord user.id from the video's React Fiber tree
    const fiberId = getUserIdFromReactFiber(video, activeCamUsers);
    if (fiberId) return fiberId;

    // 2. Direct DOM attribute if present
    const direct = video.closest("[data-user-id]")?.getAttribute("data-user-id");
    if (direct && activeCamUsers.some(u => u.id === direct)) return direct;

    // 3. Walk up ONLY while the container owns this single <video> (never climb into the shared grid!)
    let node: HTMLElement | null = video.parentElement;
    for (let depth = 0; depth < 8 && node; depth++) {
        if (node.querySelectorAll("video").length > 1) break;

        const img = node.querySelector('img[src*="/avatars/"]') as HTMLImageElement | null;
        if (img?.src) {
            const m = img.src.match(/\/avatars\/(\d+)\//);
            if (m && activeCamUsers.some(u => u.id === m[1])) return m[1];
        }

        const label = (node.getAttribute("aria-label") || "").normalize("NFKD").toLowerCase();
        if (label) {
            const matches = activeCamUsers.filter(u => {
                const dn = u.display_name.normalize("NFKD").toLowerCase();
                const un = u.username.normalize("NFKD").toLowerCase();
                return (dn && label.includes(dn)) || (un && label.includes(un));
            });
            if (matches.length === 1) return matches[0].id;
        }

        const text = (node.textContent || "").trim().normalize("NFKD").toLowerCase();
        if (text) {
            const matches = activeCamUsers.filter(u => {
                const dn = u.display_name.normalize("NFKD").toLowerCase();
                const un = u.username.normalize("NFKD").toLowerCase();
                return (dn && text.includes(dn)) || (un && text.includes(un));
            });
            if (matches.length === 1) return matches[0].id;
        }

        node = node.parentElement;
    }

    if (activeCamUsers.length === 1) return activeCamUsers[0].id;
    return null;
}

function getActiveVideos(): HTMLVideoElement[] {
    const docs: Document[] = [document];
    try {
        const popout = PopoutWindowStore?.getWindow?.("DISCORD_CHANNEL_CALL_POPOUT");
        if (popout?.document) docs.push(popout.document);
        // Also check any other open Discord popout keys just in case
        const allKeys: string[] = PopoutWindowStore?.getWindowKeys?.() ?? [];
        for (const k of allKeys) {
            const w = PopoutWindowStore?.getWindow?.(k);
            if (w?.document && !docs.includes(w.document)) {
                docs.push(w.document);
            }
        }
    } catch {
        // ignore if store isn't ready
    }

    const videos: HTMLVideoElement[] = [];
    for (const d of docs) {
        for (const v of Array.from(d.querySelectorAll("video"))) {
            if (v.paused || v.readyState < 2 || v.videoWidth <= 0 || v.videoHeight <= 0) {
                continue;
            }
            const rect = v.getBoundingClientRect();
            if (rect.width <= 0 || rect.height <= 0) {
                continue;
            }
            if (isScreenShareVideo(v)) {
                continue;
            }
            videos.push(v);
        }
    }
    // Prefer larger visible video tiles if a user has multiple <video> elements
    videos.sort((a, b) => {
        const ra = a.getBoundingClientRect();
        const rb = b.getBoundingClientRect();
        return rb.width * rb.height - ra.width * ra.height;
    });
    return videos;
}

function captureAndSendFrames() {
    if (!overlayOnline || !camCfg.show_cameras || camCfg.max_cameras <= 0) return;
    const activeCamUsers = lastParticipants
        .filter(p => p.camera_on)
        .sort((a, b) => {
            if (a.speaking !== b.speaking) return a.speaking ? -1 : 1;
            const ta = lastSpokeAt.get(a.id) ?? 0;
            const tb = lastSpokeAt.get(b.id) ?? 0;
            if (ta !== tb) return tb - ta;
            return a.display_name.localeCompare(b.display_name);
        });
    if (activeCamUsers.length === 0) return;

    const maxCams = Math.max(0, Math.min(12, camCfg.max_cameras));
    const targetUsers = activeCamUsers.slice(0, maxCams);
    const desiredFps = effectiveFpsFor(targetUsers.length);
    if (desiredFps !== currentEffectiveFps) {
        restartFrameTimer(desiredFps);
    }

    ensureCanvas();
    if (!canvas || !ctx) return;

    const videos = getActiveVideos();
    if (videos.length === 0) return;

    const used = new Set<string>();
    const unmatchedVideos: HTMLVideoElement[] = [];

    for (const video of videos) {
        const userId = matchVideoToUserId(video, targetUsers);
        if (!userId || used.has(userId)) {
            unmatchedVideos.push(video);
            continue;
        }
        used.add(userId);
        sendVideoFrame(video, userId);
    }

    // Bulletproof fallback: pair any remaining visible <video> elements stably by user.id
    const remainingUsers = targetUsers
        .filter(u => !used.has(u.id))
        .sort((a, b) => a.id.localeCompare(b.id));
    for (let i = 0; i < Math.min(unmatchedVideos.length, remainingUsers.length); i++) {
        sendVideoFrame(unmatchedVideos[i], remainingUsers[i].id);
    }
}

function sendVideoFrame(video: HTMLVideoElement, userId: string) {
    if (!canvas || !ctx) return;
    const now = Date.now();
    const inFlightSince = sendingFrame.get(userId);
    if (inFlightSince !== undefined && now - inFlightSince < 1500) {
        return;
    }
    const fw = canvas.width;
    const fh = canvas.height;
    const targetRatio = fw / fh;

    try {
        const vw = video.videoWidth;
        const vh = video.videoHeight;
        const srcRatio = vw / vh;
        let sx = 0, sy = 0, sw = vw, sh = vh;
        if (srcRatio > targetRatio) {
            sw = vh * targetRatio;
            sx = (vw - sw) / 2;
        } else {
            sh = vw / targetRatio;
            sy = (vh - sh) / 2;
        }
        ctx.drawImage(video, sx, sy, sw, sh, 0, 0, fw, fh);
        const jpegBase64 = canvas.toDataURL("image/jpeg", camCfg.quality);

        sendingFrame.set(userId, now);
        fetch(`${baseUrl()}/frame`, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ user_id: userId, jpeg_base64: jpegBase64 }),
            signal: AbortSignal.timeout(1000),
        })
            .catch(() => {})
            .finally(() => {
                if (sendingFrame.get(userId) === now) {
                    sendingFrame.delete(userId);
                }
            });
    } catch {
        sendingFrame.delete(userId);
    }
}

function onSpeaking(event: any) {
    const userId = event?.userId ? String(event.userId) : null;
    if (!userId) return;
    if (event.speakingFlags > 0) {
        speakingUsers.add(userId);
        lastSpokeAt.set(userId, Date.now());
    } else {
        speakingUsers.delete(userId);
    }
    sendState(true);
}

function onVoiceUpdate() {
    sendState(true);
}

export default definePlugin({
    name: "BunnyOverlayBridge",
    description: "Connects Vesktop with Bunny Overlay (voice, live cameras, auto-sync FPS/resolution, zero OAuth2).",
    authors: [{ name: "nikita-crt", id: 0n }],
    settings,

    start() {
        FluxDispatcher.subscribe("SPEAKING", onSpeaking);
        FluxDispatcher.subscribe("VOICE_STATE_UPDATES", onVoiceUpdate);
        FluxDispatcher.subscribe("VOICE_CHANNEL_SELECT", onVoiceUpdate);
        stateTimer = window.setInterval(() => sendState(false), 1000);
        configTimer = window.setInterval(syncConfig, 2000);
        restartFrameTimer();
        syncConfig();
        sendState(true);
    },

    stop() {
        FluxDispatcher.unsubscribe("SPEAKING", onSpeaking);
        FluxDispatcher.unsubscribe("VOICE_STATE_UPDATES", onVoiceUpdate);
        FluxDispatcher.unsubscribe("VOICE_CHANNEL_SELECT", onVoiceUpdate);
        if (stateTimer !== null) {
            clearInterval(stateTimer);
            stateTimer = null;
        }
        if (configTimer !== null) {
            clearInterval(configTimer);
            configTimer = null;
        }
        if (frameTimer !== null) {
            clearInterval(frameTimer);
            frameTimer = null;
        }
        speakingUsers.clear();
        sendingFrame.clear();
        lastParticipants = [];
        lastPayload = "";
        overlayOnline = false;
    },
});
