// Pega esto en la consola de DevTools de Vesktop (Ctrl+Shift+I -> Console)
// Fase 2+: voz, avatares, resaltado y cámaras en vivo con FPS / resolución / calidad
// sincronizados automáticamente desde `discord-overlay --settings` (GET /config).
// Para detenerlo: window.__discordOverlayBridgeStop?.()
(() => {
    window.__discordOverlayBridgeStop?.();

    const BASE_URL = "http://127.0.0.1:17420";
    const STATE_URL = `${BASE_URL}/state`;
    const FRAME_URL = `${BASE_URL}/frame`;
    const CONFIG_URL = `${BASE_URL}/config`;

    let camCfg = {
        fps: 15,
        capture_width: 320,
        capture_height: 180,
        quality: 0.78,
        show_cameras: true,
    };

    const { Common, findStore } = window.Vencord.Webpack;
    const { FluxDispatcher, SelectedChannelStore, UserStore, ChannelStore } = Common;
    const VoiceStateStore = findStore("VoiceStateStore");
    const PopoutWindowStore = findStore("PopoutWindowStore");

    const speakingUsers = new Set();
    let lastPayload = "";
    let lastParticipants = [];
    let sendingFrame = new Set();
    let frameTimer = null;
    let overlayOnline = false;

    const canvas = document.createElement("canvas");
    canvas.width = camCfg.capture_width;
    canvas.height = camCfg.capture_height;
    const ctx = canvas.getContext("2d");

    function restartFrameTimer() {
        if (frameTimer !== null) {
            clearInterval(frameTimer);
            frameTimer = null;
        }
        const intervalMs = Math.max(16, Math.round(1000 / Math.max(1, camCfg.fps)));
        frameTimer = setInterval(captureAndSendFrames, intervalMs);
    }

    async function syncConfig() {
        try {
            const resp = await fetch(CONFIG_URL);
            if (!resp.ok) {
                overlayOnline = false;
                return;
            }
            const wasOffline = !overlayOnline;
            overlayOnline = true;
            const next = await resp.json();
            const fpsChanged = next.fps && next.fps !== camCfg.fps;
            const sizeChanged =
                (next.capture_width && next.capture_width !== camCfg.capture_width) ||
                (next.capture_height && next.capture_height !== camCfg.capture_height);

            camCfg = { ...camCfg, ...next };
            if (sizeChanged) {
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
        if (!channelId) return { channel_name: null, participants: [] };

        const channel = ChannelStore.getChannel(channelId);
        const states = VoiceStateStore.getVoiceStatesForChannel(channelId) || {};

        const participants = Object.values(states).map((vs) => {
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
        return { channel_name: channel?.name ?? null, participants };
    }

    function sendState(force = false) {
        if (!overlayOnline) return;
        const json = JSON.stringify(buildPayload());
        if (!force && json === lastPayload) return;
        lastPayload = json;
        fetch(STATE_URL, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: json,
        }).catch(() => {});
    }

    function isScreenShareVideo(video) {
        const key = Object.keys(video).find(
            (k) => k.startsWith("__reactFiber$") || k.startsWith("__reactInternalInstance$")
        );
        if (!key) return false;
        let fiber = video[key];
        for (let i = 0; i < 12 && fiber; i++) {
            const p = fiber.memoizedProps;
            if (p) {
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

    function getUserIdFromReactFiber(video, activeCamUsers) {
        const validIds = new Set(activeCamUsers.map((u) => u.id));
        const key = Object.keys(video).find(
            (k) => k.startsWith("__reactFiber$") || k.startsWith("__reactInternalInstance$")
        );
        if (!key) return null;

        let fiber = video[key];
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

    function matchVideoToUserId(video, activeCamUsers) {
        const fiberId = getUserIdFromReactFiber(video, activeCamUsers);
        if (fiberId) return fiberId;

        const direct = video.closest("[data-user-id]")?.getAttribute("data-user-id");
        if (direct && activeCamUsers.some((u) => u.id === direct)) return direct;

        let node = video.parentElement;
        for (let depth = 0; depth < 8 && node; depth++) {
            if (node.querySelectorAll("video").length > 1) break;

            const img = node.querySelector('img[src*="/avatars/"]');
            if (img?.src) {
                const m = img.src.match(/\/avatars\/(\d+)\//);
                if (m && activeCamUsers.some((u) => u.id === m[1])) return m[1];
            }

            const label = (node.getAttribute("aria-label") || "").toLowerCase();
            if (label) {
                const matches = activeCamUsers.filter((u) => {
                    const dn = u.display_name.toLowerCase();
                    const un = u.username.toLowerCase();
                    return (dn && label.includes(dn)) || (un && label.includes(un));
                });
                if (matches.length === 1) return matches[0].id;
            }

            const text = (node.textContent || "").trim().toLowerCase();
            if (text) {
                const matches = activeCamUsers.filter((u) => {
                    const dn = u.display_name.toLowerCase();
                    const un = u.username.toLowerCase();
                    return (dn && text.includes(dn)) || (un && text.includes(un));
                });
                if (matches.length === 1) return matches[0].id;
            }
            node = node.parentElement;
        }

        if (activeCamUsers.length === 1) return activeCamUsers[0].id;
        return null;
    }

    function getActiveVideos() {
        const docs = [document];
        try {
            const popout = PopoutWindowStore?.getWindow?.("DISCORD_CHANNEL_CALL_POPOUT");
            if (popout?.document) docs.push(popout.document);
            const allKeys = PopoutWindowStore?.getWindowKeys?.() || [];
            for (const k of allKeys) {
                const w = PopoutWindowStore?.getWindow?.(k);
                if (w?.document && !docs.includes(w.document)) docs.push(w.document);
            }
        } catch {}
        const videos = [];
        for (const d of docs) {
            for (const v of Array.from(d.querySelectorAll("video"))) {
                if (v.paused || v.readyState < 2 || v.videoWidth <= 0 || v.videoHeight <= 0) continue;
                const rect = v.getBoundingClientRect();
                if (rect.width <= 0 || rect.height <= 0) continue;
                if (isScreenShareVideo(v)) continue;
                videos.push(v);
            }
        }
        videos.sort((a, b) => {
            const ra = a.getBoundingClientRect();
            const rb = b.getBoundingClientRect();
            return rb.width * rb.height - ra.width * ra.height;
        });
        return videos;
    }

    function captureAndSendFrames() {
        if (!overlayOnline || !camCfg.show_cameras) return;
        const activeCamUsers = lastParticipants.filter((p) => p.camera_on);
        if (activeCamUsers.length === 0) return;

        const videos = getActiveVideos();
        if (videos.length === 0) return;

        const fw = canvas.width;
        const fh = canvas.height;
        const targetRatio = fw / fh;
        const used = new Set();

        for (const video of videos) {
            const userId = matchVideoToUserId(video, activeCamUsers);
            if (!userId || used.has(userId) || sendingFrame.has(userId)) continue;
            used.add(userId);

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

                sendingFrame.add(userId);
                fetch(FRAME_URL, {
                    method: "POST",
                    headers: { "Content-Type": "application/json" },
                    body: JSON.stringify({ user_id: userId, jpeg_base64: jpegBase64 }),
                    signal: AbortSignal.timeout(1000),
                })
                    .catch(() => {})
                    .finally(() => sendingFrame.delete(userId));
            } catch {
                // Ignorar si un video aún no permite lectura en canvas
            }
        }
    }

    const onSpeaking = (e) => {
        if (!e?.userId) return;
        const id = String(e.userId);
        if (e.speakingFlags > 0) speakingUsers.add(id);
        else speakingUsers.delete(id);
        sendState(true);
    };
    const onVoice = () => sendState(true);

    FluxDispatcher.subscribe("SPEAKING", onSpeaking);
    FluxDispatcher.subscribe("VOICE_STATE_UPDATES", onVoice);
    FluxDispatcher.subscribe("VOICE_CHANNEL_SELECT", onVoice);
    const stateTimer = setInterval(() => sendState(false), 1000);
    const configTimer = setInterval(syncConfig, 2000);

    restartFrameTimer();
    syncConfig();
    sendState(true);

    window.__discordOverlayBridgeStop = () => {
        FluxDispatcher.unsubscribe("SPEAKING", onSpeaking);
        FluxDispatcher.unsubscribe("VOICE_STATE_UPDATES", onVoice);
        FluxDispatcher.unsubscribe("VOICE_CHANNEL_SELECT", onVoice);
        clearInterval(stateTimer);
        clearInterval(configTimer);
        if (frameTimer !== null) clearInterval(frameTimer);
        console.log("[DiscordOverlayBridge] Detenido.");
    };

    console.log("[DiscordOverlayBridge] Conectado (config auto-sync FPS/resolución) ->", BASE_URL);
})();
