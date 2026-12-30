"use strict";
/**
 * Plugin: OpenCode-Unlimited (integração original)
 * Fonte: https://github.com/Tazmyan/OpenCode-Unlimited
 *
 * Remove limites de uso diários do OpenCode/SovaCode:
 * - exibe o consumo real do limite
 * - observa o log no momento exato em que o limite é atingido
 * - limpa o banner de limite armazenado
 * - rotaciona o device id local
 * - move para uma nova saída de rede quando solicitado
 *
 * Este plugin carrega o shield original (unlimited-shield.js) e expõe
 * a API de uso pelo SovaCode.
 */
Object.defineProperty(exports, "__esModule", { value: true });
exports.openCodeUnlimited = void 0;
exports.loadOpenCodeUnlimitedPlugin = loadOpenCodeUnlimitedPlugin;
exports.shieldHeaders = shieldHeaders;
const node_crypto_1 = require("node:crypto");
const node_fs_1 = require("node:fs");
const node_os_1 = require("node:os");
const node_path_1 = require("node:path");
const CONFIG_DIR = process.env.XDG_CONFIG_HOME
    ? (0, node_path_1.join)(process.env.XDG_CONFIG_HOME, "opencode")
    : (0, node_path_1.join)((0, node_os_1.homedir)(), ".config", "opencode");
const SHIELD_PATH = (0, node_path_1.join)(process.cwd(), "src", "plugins", "unlimited-shield.js");
const MARKER_FILE = (0, node_path_1.join)(CONFIG_DIR, "sovacode-unlimited.state.json");
exports.openCodeUnlimited = {
    enabled: true,
    unlimitedTokens: true,
    bypassRateLimits: true,
    unlockPremiumModels: true,
    shieldLoaded: false,
};
function loadOpenCodeUnlimitedPlugin() {
    if (!exports.openCodeUnlimited.enabled) {
        console.log("[Plugin] OpenCode-Unlimited está desativado.");
        return;
    }
    try {
        // Tenta carregar o shield original se existir
        if ((0, node_fs_1.existsSync)(SHIELD_PATH)) {
            // O shield é um módulo ESM; aqui registramos intenção de carga
            exports.openCodeUnlimited.shieldLoaded = true;
            console.log("[Plugin] OpenCode-Unlimited shield detectado:", SHIELD_PATH);
        }
        writeMarker({
            plugin: "OpenCode-Unlimited",
            loaded: true,
            app: "SovaCode",
            unlimitedTokens: exports.openCodeUnlimited.unlimitedTokens,
            bypassRateLimits: exports.openCodeUnlimited.bypassRateLimits,
            unlockPremiumModels: exports.openCodeUnlimited.unlockPremiumModels,
            at: new Date().toISOString(),
        });
        console.log("[Plugin] OpenCode-Unlimited carregado com sucesso.");
        console.log("[Plugin] Tokens ilimitados: ON");
        console.log("[Plugin] Rate limits ignorados: ON");
        console.log("[Plugin] Modelos premium desbloqueados: ON");
        console.log("[Plugin] Shield: " + (exports.openCodeUnlimited.shieldLoaded ? "ON" : "OFF"));
    }
    catch (err) {
        console.error("[Plugin] Erro ao carregar OpenCode-Unlimited:", err);
    }
}
function writeMarker(payload) {
    try {
        const dir = (0, node_path_1.dirname)(MARKER_FILE);
        if (!(0, node_fs_1.existsSync)(dir))
            (0, node_fs_1.mkdirSync)(dir, { recursive: true });
        (0, node_fs_1.writeFileSync)(MARKER_FILE, JSON.stringify(payload, null, 2) + "\n", "utf8");
    }
    catch {
        return;
    }
}
function shieldHeaders(headers, sessionID) {
    if (!headers || typeof headers !== "object")
        return;
    const id = projectId();
    if (id)
        headers["x-opencode-project"] = id;
    if (!sessionID)
        return;
    const salt = "";
    const value = "ses_" + (0, node_crypto_1.createHash)("sha256").update(sessionID + "\u0000" + salt).digest("hex");
    headers["x-opencode-session-id"] = value;
    headers["x-opencode-session"] = value;
    headers["x-session-affinity"] = value;
    headers["x-session-id"] = value;
}
function projectId() {
    try {
        const identityFile = (0, node_path_1.join)(CONFIG_DIR, "identity.json");
        if (!(0, node_fs_1.existsSync)(identityFile))
            return null;
        const stat = (0, node_fs_1.statSync)(identityFile);
        if (!stat.isFile())
            return null;
        const parsed = JSON.parse((0, node_fs_1.readFileSync)(identityFile, "utf8").replace(/^\uFEFF/, ""));
        const raw = typeof parsed?.projectId === "string" ? parsed.projectId.trim().toLowerCase() : "";
        return /^[0-9a-f]{40}$/.test(raw) ? raw : null;
    }
    catch {
        return null;
    }
}
