import { sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { pickFiles } from "@api/Files";
import { dispatchGatewayEvent } from "@api/Gateway";
import { RestAPI } from "@api/RestAPI";
import { ChannelStore, PermissionStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { log } from "@utils/Logger";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

declare global {
    interface Uint8Array { toBase64(): string; }
    interface Uint8ArrayConstructor { fromBase64(data: string): Uint8Array; }
}

type Category = "hi" | "bye";
type Picture = { name: string; type: string; data: string; };

const MAX_TOTAL = 15 * 1024 * 1024;

const MIME: Record<string, string> = { jpg: "image/jpeg", jpeg: "image/jpeg", png: "image/png", gif: "image/gif", webp: "image/webp", avif: "image/avif" };
const greeting = /^(?:hi|hello|hey|hiya|howdy|heya|greetings|good\s+(?:morning|afternoon|evening)|yo|sup)(?:\s+(?:there|everyone|all|folks|guys|y['’]?all))?[.!?,\s]*$/i;
const farewell = /^(?:bye|bye\s*bye|goodbye|good\s*night|gn|farewell|see\s+(?:you|ya)(?:\s+(?:later|soon|tomorrow|around))?|catch\s+you\s+later|(?:talk|speak)\s+to\s+you\s+(?:later|soon)|take\s+care|later|cya|ttyl)[.!?,\s]*$/i;

const pictures: Record<Category, Picture[]> = { hi: [], bye: [] };

async function choose(category: Category) {
    const files = await pickFiles({ accept: Object.keys(MIME).map(type => `.${type}`).join(","), multiple: true });
    if (!files) return;
    let total = 0;
    const usable = files.flatMap(({ name, bytes }) => {
        const type = MIME[name.slice(name.lastIndexOf(".") + 1).toLowerCase()];
        if (!type || bytes.length > 10 * 1024 * 1024 || total + bytes.length > MAX_TOTAL) return [];
        total += bytes.length;
        return [{ name, type, data: bytes.toBase64() }];
    });
    if (!usable.length) return void showToast?.("HiCat pictures must be images of 10 MB or smaller, 15 MB in total.", "critical");
    pictures[category] = usable;
    await DataStore.set(`HiCat_${category}`, usable);
    showToast?.(`Saved ${usable.length} ${category} ${usable.length === 1 ? "picture" : "pictures"}.`);
}

async function send(channelId: string, content: string, flags: number, { name, type, data }: Picture) {
    try {
        const bytes = Uint8Array.fromBase64(data);
        const { body } = await RestAPI.post({ url: `/channels/${channelId}/attachments`, body: { files: [{ id: "0", filename: name, file_size: bytes.length }] } });
        const upload = body.attachments[0];
        const put = await fetch(upload.upload_url, { method: "PUT", headers: { "Content-Type": type }, body: bytes });
        if (!put.ok) throw new Error(`Upload failed with status ${put.status}`);
        await RestAPI.post({
            url: `/channels/${channelId}/messages`,
            body: { content: "", flags, attachments: [{ id: "0", filename: name, uploaded_filename: upload.upload_filename }] },
        });
    } catch (error) {
        log.error("[HiCat] Could not send a picture.", error);
        showToast?.("Could not send the picture. Your greeting was not sent.", "critical");
        sendBotMessage(channelId, { content: `HiCat could not send a picture instead of: ${content}` });
    }
}

definePlugin({
    name: "HiCat",
    description: "Replaces greetings and farewells with pictures (when possible).",
    authors: [DeadboltDevs.maws],

    settingsAboutComponent: () => ({
        type: "stack",
        gap: 8,
        children: [
            { type: "text", text: "Choose JPG, PNG, GIF, WebP or AVIF pictures for greetings and farewells. Replies are sent as normal text." },
            {
                type: "row",
                gap: 8,
                children: [
                    { type: "button", id: "hi", label: "Choose greeting pictures", action: "hi" },
                    { type: "button", id: "bye", label: "Choose farewell pictures", action: "bye" },
                ],
            },
        ],
    }),
    onAboutAction(action) {
        choose(action as Category).catch(error => log.error("[HiCat] Could not save the pictures.", error));
    },

    async start() {
        for (const category of ["hi", "bye"] as const) pictures[category] = (await DataStore.get<Picture[]>(`HiCat_${category}`)) ?? [];
    },

    onBeforeMessageSend(channelId, message, options) {
        if (options.uploads.length || options.stickerIds.length || options.messageReference) return;
        const content = message.content.trim();
        const category = greeting.test(content) ? "hi" : farewell.test(content) ? "bye" : null;
        if (!category || !pictures[category].length) return;

        const channel = ChannelStore.getChannel(channelId);
        if (!channel || (channel.guild_id && !PermissionStore.can(PermissionsBits.ATTACH_FILES, channel))) return;

        const list = pictures[category];
        const picture = list[Math.floor(Math.random() * list.length)];
        const { nonce, flags } = message;
        setTimeout(() => {
            send(channelId, content, flags, picture);
            dispatchGatewayEvent("MESSAGE_DELETE", { id: nonce, channel_id: channelId });
        });
        return { cancel: true };
    },
});
