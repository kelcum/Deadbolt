import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const KINDS: Record<string, string> = {
    exe: "a Windows program", msi: "a Windows installer", scr: "a Windows screensaver, which runs like a program", com: "a Windows program", pif: "a Windows shortcut that runs a program",
    bat: "a Windows script", cmd: "a Windows script", ps1: "a PowerShell script", vbs: "a Windows script", vbe: "a Windows script", js: "a script Windows can run", jse: "a script Windows can run",
    wsf: "a Windows script", hta: "a Windows web app that runs with full access", lnk: "a Windows shortcut that can run anything", url: "an internet shortcut",
    reg: "a Windows registry change", cpl: "a Windows control panel item", msc: "a Windows console file", jar: "a Java program", appx: "a Windows app package", msix: "a Windows app package",
    apk: "an Android app", xapk: "an Android app", dmg: "a macOS disk image", pkg: "a macOS installer", app: "a macOS app", command: "a macOS script", sh: "a shell script",
    docm: "a Word file with macros", xlsm: "an Excel file with macros", pptm: "a PowerPoint file with macros", iso: "a disk image that can hide programs", img: "a disk image that can hide programs", vhd: "a disk image that can hide programs",
};
const DOCUMENT = /^(jpe?g|png|gif|webp|mp4|mov|mp3|wav|pdf|docx?|xlsx?|pptx?|txt|zip|rar|7z)$/;

const settings = definePluginSettings({
    extraExtensions: {
        type: OptionType.STRING,
        description: "More file endings to warn about, separated by commas.",
        default: "",
    },
    ignoreOwn: {
        type: OptionType.BOOLEAN,
        description: "Don't warn about files you sent yourself.",
        default: true,
    }
});

function risky(name: string) {
    const parts = name.toLowerCase().split(".");
    if (parts.length < 2) return null;
    const ext = parts[parts.length - 1];
    const extra = settings.store.extraExtensions.split(",").map(e => e.trim().replace(/^\./, "").toLowerCase()).filter(Boolean);
    const kind = (Object.hasOwn(KINDS, ext) ? KINDS[ext] : null) ?? (extra.includes(ext) ? `a .${ext} file` : null);
    if (!kind) return null;
    const fake = parts.length > 2 && DOCUMENT.test(parts[parts.length - 2]);
    return fake ? `pretends to be a .${parts[parts.length - 2]} file but is really ${kind}.` : `is ${kind}.`;
}

definePlugin({
    name: "SafeFileWarning",
    description: "Warns under a message when an attachment is a program, script, installer or a file that hides its real type.",
    tags: ["Utility", "Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    renderMessageAccessory({ message }) {
        if (settings.store.ignoreOwn && message.author?.id === UserStore.getCurrentUser()?.id) return null;
        const warnings: string[] = (message.attachments ?? []).flatMap((a: any) => {
            const reason = risky(a.filename);
            return reason ? [`${a.filename} ${reason}`] : [];
        });
        if (!warnings.length) return null;
        return {
            type: "card",
            gap: 2,
            children: [
                { type: "text", text: "Only open this if you trust the sender.", weight: 600, color: "warn" },
                ...warnings.map(text => ({ type: "text" as const, text, size: 13 })),
            ],
        };
    },
});
