import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const SHOWN = 100;

migratePluginSettings("MultiSelect", "Multi-select");

const settings = definePluginSettings({
    confirmClose: {
        type: OptionType.BOOLEAN,
        description: "Ask for confirmation before bulk closing DMs.",
        default: true,
    },
    closeDelay: {
        type: OptionType.SLIDER,
        description: "Delay between closing each DM (ms). Higher is safer against rate limits.",
        markers: [150, 250, 350, 500, 750, 1000],
        default: 350,
    },
});

const selected = new Set<string>();
let picker: Equicord.CustomModalHandle | undefined;
let filter = "";
let run = 0;
let closing = false;

const recipientOf = (channel: Record<string, any>): string | undefined => channel.recipient_ids?.[0] ?? channel.recipients?.[0]?.id;

function nameOf(channel: Record<string, any>) {
    const id = recipientOf(channel);
    const user = (id ? UserStore.getUser(id) : undefined) ?? channel.recipients?.[0];
    return user?.global_name || user?.username || "Unknown user";
}

function dms() {
    return ChannelStore.getChannels()
        .filter(channel => channel.type === 1)
        .sort((a, b) => Number(BigInt(b.last_message_id ?? b.id) - BigInt(a.last_message_id ?? a.id)));
}

function toggle(id: string) {
    if (!selected.delete(id)) selected.add(id);
}

function view() {
    const found = dms().filter(channel => nameOf(channel).toLowerCase().includes(filter.toLowerCase()));
    const body: Equicord.UiNode = {
        type: "stack",
        gap: 8,
        children: [
            { type: "input", id: "vc-multiselect-filter", value: filter, placeholder: "Search DMs", action: "filter" },
            { type: "text", text: `${selected.size} selected`, size: 12, color: "muted" },
            {
                type: "scroll",
                maxHeight: 360,
                gap: 6,
                children: found.slice(0, SHOWN).map((channel): Equicord.UiNode => ({ type: "checkbox", label: nameOf(channel), value: selected.has(channel.id), action: `dm:${channel.id}` })),
            },
            ...(found.length ? [] : [{ type: "text" as const, text: "No DMs found.", color: "muted" as const }]),
            ...(found.length > SHOWN ? [{ type: "text" as const, text: `Showing ${SHOWN} of ${found.length}. Search by name to find the others.`, size: 12, color: "muted" as const }] : []),
        ],
    };
    const footer: Equicord.CustomModalFooterButton[] = [
        { label: "Cancel", action: "cancel", variant: "secondary" },
        { label: "Clear", action: "clear", variant: "secondary" },
        { label: "Close DMs", action: "close", variant: "danger", disabled: !selected.size },
    ];
    return { body, footer };
}

function openPicker() {
    filter = "";
    picker = openModal({
        title: "Multi-select",
        ...view(),
        onAction(action, value) {
            if (action === "cancel") {
                picker?.close();
                return;
            }
            if (action === "close") {
                if (!settings.store.confirmClose) picker?.close();
                closeSelected();
                return;
            }
            if (action === "filter") filter = value ?? "";
            else if (action === "clear") selected.clear();
            else if (action.startsWith("dm:")) toggle(action.slice(3));
            picker?.update(view());
        },
    });
}

function closeSelected() {
    const ids = [...selected];
    if (!ids.length || closing) return;
    if (!settings.store.confirmClose) {
        closeAll(ids);
        return;
    }
    confirmAction({
        title: "Multi-select",
        body: `Close ${ids.length} DM${ids.length === 1 ? "" : "s"}? (This only hides them from your list.)`,
        confirmText: "Close DMs",
        onConfirm: () => { closeAll(ids); },
    });
}

async function closeAll(ids: string[]) {
    if (closing) return;
    closing = true;
    const current = run;
    let closed = 0;
    let failed = 0;
    for (const id of ids) {
        selected.delete(id);
        if (ChannelStore.getChannel(id)?.type !== 1) continue;
        if (closed + failed) await new Promise<void>(resolve => setTimeout(resolve, settings.store.closeDelay));
        if (current !== run) return;
        await RestAPI.del({ url: `/channels/${id}` }).then(() => closed++, () => failed++);
    }
    if (current !== run) return;
    closing = false;
    showToast?.(`Closed ${closed} DM${closed === 1 ? "" : "s"}.${failed ? ` ${failed} could not be closed.` : ""}`, failed ? "critical" : "success");
}

definePlugin({
    name: "MultiSelect",
    description: "Select multiple DMs from a list or their right click menu, then bulk close them. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Chat", "Utility"],
    settings,

    toolboxActions: { "Multi-select DMs": openPicker },

    contextMenus: {
        "user-context"(children, { userId }) {
            if (!userId) return;
            const channel = dms().find(c => recipientOf(c) === userId);
            if (!channel) return;
            const group: Equicord.ContextMenuRow[] = [
                { id: "vc-multiselect-toggle", label: "Select DM", checked: selected.has(channel.id), onClick: () => toggle(channel.id) },
            ];
            if (selected.size) group.push(
                { id: "vc-multiselect-close", label: `Close ${selected.size} selected DM${selected.size === 1 ? "" : "s"}`, danger: true, onClick: closeSelected },
                { id: "vc-multiselect-clear", label: "Clear DM selection", onClick: () => selected.clear() },
            );
            children.push(group);
        },
    },

    stop() {
        run++;
        closing = false;
        selected.clear();
        picker?.close();
        picker = undefined;
    },
});
