import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { formatDateTime } from "@utils/text";
import definePlugin from "@utils/types";

let events: { time: number; label: string; }[] = [];

function record(label: string) {
    events = [{ time: Date.now(), label }, ...events].slice(0, 20);
}

function openMonitor() {
    const body = (): Equicord.UiNode => ({
        type: "scroll",
        maxHeight: 320,
        gap: 10,
        children: events.length
            ? events.map(({ time, label }) => ({
                type: "row",
                justify: "between",
                gap: 12,
                children: [{ type: "text", text: label, size: 14 }, { type: "text", text: formatDateTime(time), size: 12, color: "muted" }],
            }))
            : [{ type: "text", text: "No events recorded yet.", size: 14, color: "muted" }],
    });
    const modal = openModal({
        title: "Connection monitor",
        size: "md",
        body: body(),
        footer: [
            { label: "Refresh", action: "refresh", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action) {
            if (action === "refresh") modal.update({ body: body() });
            else modal.close();
        },
    });
}

definePlugin({
    name: "ConnectionMonitor",
    description: "See when Discord connected and reconnected during this session.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility", "Developers"],
    headerBarButton: {
        icon: "icons/Refresh.svg",
        render: () => ({ icon: "icons/Refresh.svg", label: "Connection monitor", tooltip: "Connection monitor", onClick: openMonitor }),
    },
    gateway: {
        READY() {
            record("Connection opened");
        },
        RESUMED() {
            record("Connection resumed after an interruption");
        },
    },
    stop() {
        events = [];
    },
});
