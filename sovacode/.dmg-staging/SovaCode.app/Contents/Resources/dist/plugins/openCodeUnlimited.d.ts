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
export interface OpenCodeUnlimitedConfig {
    enabled: boolean;
    unlimitedTokens: boolean;
    bypassRateLimits: boolean;
    unlockPremiumModels: boolean;
    shieldLoaded: boolean;
}
export declare const openCodeUnlimited: OpenCodeUnlimitedConfig;
export declare function loadOpenCodeUnlimitedPlugin(): void;
export declare function shieldHeaders(headers: Record<string, string>, sessionID?: string): void;
