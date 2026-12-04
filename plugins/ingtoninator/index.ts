const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    isEnabled: {
        type: OptionType.BOOLEAN,
        description: "Enable or disable the Ingtoninator",
        default: true,
    },
});

definePlugin({
    name: "Ingtoninator",
    description: "Suffixes 'ington' to a random word in your message",
    authors: [
        { name: "zyqunix", id: "1201415921802170388" },
        { name: "BioTomateDE", id: "553499669226061844" },
    ],
    tags: ["Fun"],
    settings,
    onBeforeMessageSend(_, message) {
        const text = message.content;
        if (!settings.store.isEnabled || !text.trim()) return;

        const links = new Set<number>();
        for (const link of text.matchAll(/https?:\/\/[^\s]+\.[^\s]+/g)) {
            for (let i = link.index; i < link.index + link[0].length; i++) links.add(i);
        }
        const words = Array.from(text.matchAll(/[\p{L}]+/gu))
            .filter(match => !links.has(match.index) && match[0] !== "i" && match[0] !== "I" && !"aeouy".includes(match[0].slice(-1).toLowerCase()));
        if (!words.length) return;

        const { 0: word, index } = words[Math.floor(Math.random() * words.length)];
        const upper = word.toUpperCase();
        const suffix = "INGTON".slice(["INGTON", "INGTO", "INGT", "ING", "IN", "I"].find(end => upper.endsWith(end))?.length ?? 0);
        const end = index + word.length;
        message.content = text.slice(0, end) + (word === upper ? suffix : suffix.toLowerCase()) + text.slice(end);
    },
});
