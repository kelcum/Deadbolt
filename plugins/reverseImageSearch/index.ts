import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { MessageStore, SelectedChannelStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openExternal } from "@utils/native";
import definePlugin from "@utils/types";

const Engines: Record<string, string> = {
    Google: "https://lens.google.com/uploadbyurl?url=",
    Yandex: "https://yandex.com/images/search?rpt=imageview&url=",
    SauceNAO: "https://saucenao.com/search.php?url=",
    IQDB: "https://iqdb.org/?url=",
    Bing: "https://www.bing.com/images/search?view=detailv2&iss=sbi&q=imgurl:",
    TinEye: "https://www.tineye.com/search?url=",
    ImgOps: "https://imgops.com/start?url=",
};

const searchMenu: NavContextMenuPatchCallback = (children, { navId, channelId, messageId, attachmentId }) => {
    if (!channelId && attachmentId) channelId = SelectedChannelStore.getChannelId() ?? undefined;
    if (!channelId) return;
    const message = messageId ? MessageStore.getMessage(channelId, messageId) : undefined;
    if (!message && !attachmentId) return;
    const attachments = message?.attachments ?? [];
    let attachment = attachmentId
        ? attachments.find((item: any) => item.id === attachmentId)
        : attachments.length === 1 ? attachments[0] : undefined;
    if (attachmentId && !attachment && navId !== "message") {
        for (const cached of MessageStore.getMessages(channelId)) {
            attachment = cached.attachments?.find((item: any) => item.id === attachmentId);
            if (attachment) break;
        }
    }
    if (attachmentId && !attachment) return;
    if (attachment && !attachment.content_type?.startsWith("image/") && !/\.(png|jpe?g|gif|webp|avif|bmp)$/i.test(attachment.filename)) return;

    const embed = !attachments.length && message?.embeds?.length === 1 ? message.embeds[0] : undefined;
    const image = attachment ?? embed?.image ?? embed?.thumbnail;
    const src = image?.url ?? image?.proxy_url ?? (!image && !attachments.length && message?.content?.trim().match(/^https?:\/\/\S+\.(?:png|jpe?g|gif|webp|avif|bmp)(?:\?\S*)?$/i)?.[0]);
    if (typeof src !== "string" || !/^https?:\/\//i.test(src) || !URL.canParse(src)) return;

    const group = findGroupChildrenByChildId(navId === "message" ? "copy-link" : "copy-native-link", children);
    if (!group && navId === "message") return;
    const encoded = encodeURIComponent(src);
    (group ?? children).push({
        id: "search-image",
        label: "Search Image",
        icon: "icons/MagnifyingGlass.svg",
        children: [
            ...Object.entries(Engines).map(([engine, url]) => ({
                id: `search-image-${engine}`,
                label: engine,
                icon: engine === "Google" ? "icons/GoogleNeutral.svg" : undefined,
                onClick() {
                    openExternal?.(url + encoded);
                },
            })),
            {
                id: "search-image-all",
                label: "All",
                icon: "icons/LinkExternalMedium.svg",
                onClick() {
                    for (const url of Object.values(Engines)) openExternal?.(url + encoded);
                },
            },
        ],
    });
};

definePlugin({
    name: "ReverseImageSearch",
    description: "Adds ImageSearch to image context menus",
    authors: [Devs.Ven, Devs.Nuckyz],
    searchTerms: ["ImageUtilities"],
    isVencord: true,
    tags: ["Media", "Utility"],

    contextMenus: {
        "message": searchMenu,
        "image-context": searchMenu,
    },
});
