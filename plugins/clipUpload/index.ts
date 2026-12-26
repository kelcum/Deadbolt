import { pickFiles } from "@api/Files";
import { isPluginEnabled } from "@api/PluginManager";
import { RestAPI } from "@api/RestAPI";
import { Settings } from "@api/Settings";
import { ChannelStore, PermissionStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { EquicordDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";
import { getApplicationId } from "../clipsEnhancements/activity";

const CLIP_FOOTER = Uint8Array.from("75756964a1c8529933464db888f083f57a75a5ef".match(/../g)!, pair => parseInt(pair, 16));

let generation = 0;

definePlugin({
    name: "ClipUpload",
    description: "Adds a button to upload a local video file as a Discord clip.",
    tags: ["Media", "Utility"],
    authors: [EquicordDevs.qdnx, EquicordDevs.BachLe2000, EquicordDevs.pandaptable, EquicordDevs.Nyro, EquicordDevs.Jahsohsani],

    stop() {
        generation++;
    },

    contextMenus: {
        "channel-attach"(children, context) {
            const channelId = context.channelId ?? SelectedChannelStore.getChannelId();
            const userId = UserStore.getCurrentUser()?.id;
            if (!channelId || !userId) return;
            const channel = ChannelStore.getChannel(channelId);
            if (channel?.guild_id && !PermissionStore.can(PermissionsBits.ATTACH_FILES, channel)) return;
            children.push([{
                id: "upload-clip",
                label: "Upload Clip File",
                async onClick() {
                    const token = ++generation;
                    const current = () => token === generation && channelId === SelectedChannelStore.getChannelId()
                        && userId === UserStore.getCurrentUser()?.id;
                    let file;
                    try {
                        file = (await pickFiles({ accept: ".mp4,.m4v" }))?.[0];
                    } catch {
                        showToast?.("Choose an MP4 file up to 32 MiB.", "danger");
                        return;
                    }
                    if (!current() || !file) return;
                    const { name, bytes } = file;
                    if (!/\.(mp4|m4v)$/i.test(name) || !bytes.length) {
                        showToast?.("Choose a non-empty MP4 or M4V file.", "danger");
                        return;
                    }
                    let metadata: { applicationName?: string; applicationId?: string; users?: (string | { id?: string; })[]; } | undefined;
                    for (let i = bytes.lastIndexOf(CLIP_FOOTER[0]); i > 0; i = bytes.lastIndexOf(CLIP_FOOTER[0], i - 1)) {
                        if (!CLIP_FOOTER.every((byte, j) => bytes[i + j] === byte)) continue;
                        const payload = bytes.subarray(i + CLIP_FOOTER.length);
                        try {
                            const parsed = JSON.parse(new TextDecoder().decode(payload));
                            const item = Array.isArray(parsed) ? parsed[0] : parsed;
                            if (item && typeof item === "object" && (item.applicationName || item.applicationId || item.users)) metadata = item;
                        } catch {
                            showToast?.("Could not read clip metadata.", "danger");
                            return;
                        }
                        payload.fill(" ".charCodeAt(0));
                        payload.set(new TextEncoder().encode("{}"));
                        break;
                    }
                    const fields: Record<string, string> = {
                        Title: name.replace(/\.[^.]+$/, ""),
                        Filename: name,
                        Message: "",
                        "Application ID": "",
                        "Participant IDs": "",
                        "Created at": new Date().toISOString(),
                    };
                    const flags: Record<string, boolean> = { Spoiler: false, Remix: false, Thumbnail: false };
                    let uploading = false;
                    const body = (): Equicord.UiNode => ({
                        type: "scroll", gap: 6, maxHeight: 430,
                        children: [
                            ...(metadata ? [{ type: "button" as const, id: "metadata", label: "Use Clip Metadata", action: "metadata" }] : []),
                            ...Object.entries(fields).flatMap(([label, value]): Equicord.UiNode[] => [
                                { type: "text", text: label },
                                { type: "input", id: label, value, action: label },
                            ]),
                            ...Object.entries(flags).map(([label, value]): Equicord.UiNode => (
                                { type: "checkbox", label, value, action: label }
                            )),
                        ],
                    });
                    const modal = openModal({
                        title: "Upload clip to " + (channel?.name || channelId),
                        body: body(),
                        footer: [{ label: "Upload", action: "upload", variant: "primary" }],
                        onClose() {
                            if (generation === token) generation++;
                        },
                        async onAction(action, value) {
                            if (uploading) return;
                            if (action === "metadata" && metadata) {
                                if (typeof metadata.applicationName === "string" && metadata.applicationName.trim()) fields.Title = metadata.applicationName;
                                if (!fields["Application ID"].trim() && typeof metadata.applicationId === "string" && /^\d{17,20}$/.test(metadata.applicationId)) {
                                    fields["Application ID"] = metadata.applicationId;
                                }
                                if (!fields["Participant IDs"].trim() && Array.isArray(metadata.users)) {
                                    const ids = metadata.users.map(user => typeof user === "string" ? user : user?.id)
                                        .filter(id => typeof id === "string" && /^\d{17,20}$/.test(id));
                                    fields["Participant IDs"] = [...new Set(ids)].join(", ");
                                }
                                modal.update({ body: body() });
                                return;
                            }
                            if (Object.hasOwn(fields, action)) fields[action] = value ?? "";
                            if (Object.hasOwn(flags, action)) {
                                flags[action] = !flags[action];
                                modal.update({ body: body() });
                            }
                            if (action !== "upload") return;
                            if (!current()) {
                                modal.close();
                                return;
                            }

                            const title = fields.Title.trim();
                            const filename = fields.Filename.trim();
                            const created = new Date(fields["Created at"]);
                            const ids = [...new Set(fields["Participant IDs"].split(/[,\s]+/).filter(Boolean))];
                            const game = fields["Application ID"].trim();
                            if (!title || !/^[^\\/]+\.(mp4|m4v)$/i.test(filename) || !Number.isFinite(created.getTime())) {
                                showToast?.("Check the title, filename and date.", "danger");
                                return;
                            }
                            if ([game, ...ids].some(id => id && !/^\d{17,20}$/.test(id))) {
                                showToast?.("Enter numeric application and participant IDs.", "danger");
                                return;
                            }

                            const applicationId = game || (isPluginEnabled("ClipsEnhancements")
                                ? getApplicationId(title, Settings.plugins.ClipsEnhancements.richPresenceTagging ?? "whenMatched")
                                : null);
                            const clip = {
                                id: "0", filename, title, is_clip: true,
                                is_spoiler: flags.Spoiler, is_remix: flags.Remix, is_thumbnail: flags.Thumbnail,
                                clip_created_at: created.toISOString(), clip_participant_ids: ids,
                                ...(applicationId ? { application_id: applicationId } : {}),
                            };
                            const url = `/channels/${channelId}`;
                            const content = fields.Message;
                            uploading = true;
                            modal.update({ footer: [{ label: "Uploading", action, disabled: true }] });
                            try {
                                const reservation = await RestAPI.post({
                                    url: url + "/attachments",
                                    body: { content, files: [{ ...clip, file_size: bytes.length, original_content_type: "video/mp4" }] },
                                });
                                if (!current()) return;
                                const slot = reservation.body?.attachments?.[0];
                                if (!reservation.ok || !slot?.upload_url || !slot.upload_filename) throw new Error();
                                const put = await fetch(slot.upload_url, { method: "PUT", body: bytes });
                                if (!current()) return;
                                if (!put.ok) throw new Error();
                                const sent = await RestAPI.post({
                                    url: url + "/messages",
                                    body: {
                                        content, allowed_mentions: { parse: [] },
                                        attachments: [{ ...clip, filesize: bytes.length, uploaded_filename: slot.upload_filename }],
                                    },
                                });
                                if (!current()) return;
                                if (!sent.ok) throw new Error();
                                generation++;
                                modal.close();
                                showToast?.("Clip uploaded.", "success");
                            } catch {
                                if (current()) showToast?.("Upload failed. Use a Discord clip with H.264 video and AAC audio.", "danger");
                            } finally {
                                uploading = false;
                                if (current()) modal.update({ footer: [{ label: "Upload", action, variant: "primary" }] });
                            }
                        },
                    });
                },
            }]);
        },
    },
});
