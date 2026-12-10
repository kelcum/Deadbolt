const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];
let saving = false;

type SerializedOverwrite = {
    id: string;
    type: number;
    allow: string;
    deny: string;
};

function serializePermissionOverwrites(category: Record<string, any>): SerializedOverwrite[] {
    const raw = category.permission_overwrites ?? category.permissionOverwrites;
    const list: any[] = Array.isArray(raw)
        ? raw
        : raw && typeof raw === "object"
            ? Object.values(raw)
            : [];
    return list
        .filter(ow => ow && typeof ow.id === "string")
        .map(ow => ({
            id: ow.id,
            type: Number(ow.type ?? 0),
            allow: String(ow.allow ?? "0"),
            deny: String(ow.deny ?? "0"),
        }));
}

async function duplicateCategory(categoryId: string, copyPermissions: boolean, rawName: string): Promise<void> {
    const name = rawName.trim();
    if (!name) throw new Error("Category name cannot be empty.");
    if (name.length > 100) throw new Error("A category name can contain up to 100 characters.");

    const source = getCategory(categoryId);
    if (!source) throw new Error("The original category no longer exists.");

    await RestAPI.post({
        url: `/guilds/${source.guild_id}/channels`,
        body: {
            name,
            type: 4,
            permission_overwrites: copyPermissions ? serializePermissionOverwrites(source) : [],
        },
    });
}

function getCategory(id?: string): Record<string, any> | undefined {
    const channel = id && stores.channel(id);
    return channel && Number(channel.type) === 4 && channel.guild_id ? channel : undefined;
}

function handleContextMenuClick(event: Equicord.UiClickEvent): void {
    const category = getCategory(event.channelId);
    if (!category) {
        native.showToast?.("Right-click a server category to duplicate it.", "warning");
        return;
    }
    const name = String(category.name ?? "").trim();
    if (!name) {
        native.showToast?.("The original category has no name.", "warning");
        return;
    }
    ui.modals.confirm({
        title: "Create Category",
        body: `Create another category named “${name}” with the same permission overwrites?`,
        confirmText: "Create Category",
        onConfirm() {
            if (saving) return;
            saving = true;
            void duplicateCategory(category.id, true, name)
                .then(() => native.showToast?.("Category created.", "success"))
                .catch(err => {
                    const msg = err instanceof Error && err.message
                        ? err.message
                        : "Could not create the category. Check your permissions and try again.";
                    native.showToast?.(msg, "danger");
                })
                .finally(() => {
                    saving = false;
                });
        },
    });
}

definePlugin({
    name: "DuplicateCategory",
    description: "Adds an option to duplicate a category with the same permissions.",
    tags: ["Utility"],
    authors: [{ name: "lethied", id: "892246841016590386" }],

    start() {
        const menuItem = {
            icon: "icons/Copy.svg",
            id: "vc-duplicate-category",
            label: "Duplicate Category",
            onClick: handleContextMenuClick,
        };
        cleanups.push(
            ui.contextMenus.add("channel-context", menuItem),
            ui.contextMenus.add("channel-category-context", menuItem),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        saving = false;
    },

    commands: [
        {
            name: "dupcategory",
            description: "Duplicate a category with optional permission overwrites and a custom name",
            usage: "/dupcategory <categoryId> [--without-permissions] [name]",
            execute(ctx) {
                const [id, ...args] = ctx.args;
                const category = getCategory(id?.replace(/[<#>]/g, ""));
                if (!category) return { reply: "Usage: /dupcategory <categoryId> [--without-permissions] [name]" };
                const copyPermissions = args[0] !== "--without-permissions";
                const name = args.slice(copyPermissions ? 0 : 1).join(" ").trim() || String(category.name ?? "").trim();
                if (!name) return { reply: "Category name cannot be empty." };
                if (name.length > 100) return { reply: "A category name can contain up to 100 characters." };
                void duplicateCategory(category.id, copyPermissions, name)
                    .then(() => messages.sendBotMessage(ctx.channelId, "Category created."))
                    .catch(err => {
                        const msg = err instanceof Error && err.message
                            ? err.message
                            : "Could not create the category. Check your permissions and try again.";
                        messages.sendBotMessage(ctx.channelId, msg);
                    });
                return { cancel: true };
            },
        },
    ],
});
