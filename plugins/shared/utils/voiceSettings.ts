export type VoiceSettings = Equicord.VoiceSettings;
export type InputMode = Equicord.InputMode;

export function getVoiceSettings(userIds: string[] = []): Promise<VoiceSettings | null> {
    return new Promise(resolve => {
        let request: number | null = null;
        const off = equicord.gateway.on("equicord:voice-settings", (data: { request: number; settings: VoiceSettings; }) => {
            if (data.request === request) finish(data.settings);
        });
        const timer = setTimeout(() => finish(null), 5000);
        function finish(settings: VoiceSettings | null) {
            clearTimeout(timer);
            off();
            resolve(settings);
        }
        request = equicord.native.requestVoiceSettings?.(userIds) ?? null;
        if (request === null) finish(null);
    });
}
