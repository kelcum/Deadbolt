import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { formatDateTime } from "@utils/text";
import definePlugin from "@utils/types";

let events: { time: number; label: string; }[] = [];
let account: string | undefined;
let modal: Equicord.CustomModalHandle | undefined;

function record(label: string) {
    events = [{ time: Date.now(), label }, ...events].slice(0, 20);
}

function openMonitor() {
    const body = (): Equicord.UiNode => ({
        type: "scroll",
        maxHeight: 320,
        gap: 10,
        children: [
            { type: "row", justify: "between", gap: 12, children: [{ type: "text", text: "Last Discord event", size: 14, color: "muted" }, { type: "text", text: events[0]?.label ?? "Not observed", size: 14 }] },
            { type: "text", text: "EVENT HISTORY", size: 12, weight: 600, color: "muted" },
            ...events.length
                ? events.map(({ time, label }): Equicord.UiNode => ({
                    type: "row",
                    justify: "between",
                    gap: 12,
                    children: [{ type: "text", text: label, size: 14 }, { type: "text", text: formatDateTime(time), size: 12, color: "muted" }],
                }))
                : [{ type: "text" as const, text: "No events recorded yet.", size: 14 as const, color: "muted" }],
            { type: "text", text: "Session only.", size: 12, color: "muted" },
        ],
    });
    modal?.close();
    modal = openModal({
        title: "Connection monitor",
        size: "md",
        body: body(),
        footer: [
            { label: "Refresh", action: "refresh", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action) {
            if (action === "refresh") modal?.update({ body: body() });
            else modal?.close();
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
            const id = UserStore.getCurrentUser()?.id;
            if (id !== account) events = [];
            account = id;
            record("Connection opened");
        },
        RESUMED() {
            record("Connection resumed after an interruption");
        },
    },
    stop() {
        events = [];
        account = undefined;
        modal?.close();
    },
});
