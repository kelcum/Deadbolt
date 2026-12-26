import { UserStore } from "@api/Stores";

export interface Reactor {
    id: string;
    username?: string;
    global_name?: string;
    avatar?: string;
}

export function reactorAvatar(user: Reactor, size: number) {
    const cached = UserStore.getUser(user.id);
    const name = user.global_name || cached?.global_name || user.username || cached?.username || user.id;
    const hash = user.avatar ?? cached?.avatar;
    const src = hash ? "https://cdn.discordapp.com/avatars/" + user.id + "/" + hash + ".png?size=64" : undefined;
    return { type: "avatar" as const, userId: user.id, name, src, size };
}

export function reactorRow(user: Reactor, clickable: boolean, detail?: string): Equicord.UiNode {
    const avatar = reactorAvatar(user, 28);
    const { name } = avatar;
    const children: Equicord.UiNode[] = [
        avatar,
        clickable ? { type: "user_mention", userId: user.id, name } : { type: "text", text: name },
    ];
    if (detail) children.push({ type: "text", text: detail, color: "muted" });
    return { type: "row", gap: 8, align: "center", wrap: true, children };
}
