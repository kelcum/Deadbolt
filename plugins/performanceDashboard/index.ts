import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { getDebugInfo, showToast } from "@utils/native";
import definePlugin from "@utils/types";

const SAMPLE_MS = 100;

function openDashboard() {
    let delay: number | undefined;

    const rows = () => {
        const info = getDebugInfo?.();
        return [
            ...(info ? [
                ["Enabled plugins", `${info.enabledCount} of ${info.totalPlugins}`],
                ["Your own plugins", String(info.userplugins.length)],
                ["Added buttons and menus", String(Object.values(info.extensionCounts).reduce((sum, count) => sum + count, 0))],
                ["Commands", String(info.commandCount)],
                ["Plugin styles", String(info.styleCount)],
                ["Version", `${info.equicordVersion}, build ${info.gitHash.slice(0, 9)}`],
                ["System", `${info.os} ${info.arch}`],
            ] : []),
            ["Plugin delay", delay === undefined ? "Measuring..." : `${delay} ms`],
        ];
    };
    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 12,
        children: [
            ...rows().map(([label, value]): Equicord.UiNode => ({
                type: "row",
                gap: 12,
                justify: "between",
                children: [{ type: "text", text: label, color: "muted" }, { type: "text", text: value, weight: 600 }],
            })),
            { type: "text", text: "Plugin delay is how late plugin code ran just now. A high number means a plugin is keeping the others waiting.", size: 12, color: "muted" },
        ],
    });
    const measure = () => {
        delay = undefined;
        const start = Date.now();
        setTimeout(() => {
            delay = Math.max(0, Date.now() - start - SAMPLE_MS);
            modal.update({ body: body() });
        }, SAMPLE_MS);
    };

    const modal = openModal({
        title: "Performance",
        size: "md",
        body: body(),
        footer: [
            { label: "Copy", action: "copy", variant: "secondary" },
            { label: "Refresh", action: "refresh", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action) {
            if (action === "close") modal.close();
            else if (action === "refresh") measure();
            else if (copyToClipboard?.(rows().map(row => row.join(": ")).join("\n"))) showToast?.("Copied.", "success");
            else showToast?.("Clipboard unavailable.", "critical");
        },
    });
    measure();
}

definePlugin({
    name: "PerformanceDashboard",
    description: "Check plugin counts and how quickly plugins respond.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility", "Developers"],
    toolboxActions: { Performance: openDashboard },
    settingsAboutComponent: () => ({ type: "button", id: "open-performance", label: "Open Performance", action: "open" }),
    onAboutAction: openDashboard,
    headerBarButton: {
        icon: "icons/Timer.svg",
        render: () => ({ icon: "icons/Timer.svg", label: "Performance", tooltip: "Performance", onClick: openDashboard }),
    },
});
