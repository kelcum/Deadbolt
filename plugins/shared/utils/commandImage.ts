import { pickFiles } from "@api/Files";
import { decode } from "@api/Images";
import { DraftType, UploadAttachmentStore, UploadManager } from "@api/Stores";

export async function commandImage(channelId: string): Promise<Equicord.ImageFrame | undefined> {
    const upload = UploadAttachmentStore.getUpload(channelId, "image", DraftType.SlashCommand);
    if (!upload) {
        const files = await pickFiles({ accept: ".png,.jpg,.jpeg,.webp,.gif" });
        if (!files?.length) return;
        return (await decode(files[0].bytes))[0];
    }
    try {
        if (!upload.isImage) throw new Error("Upload is not an image.");
        return (await decode(await upload.item.file.bytes()))[0];
    } finally {
        if (UploadAttachmentStore.getUpload(channelId, "image", DraftType.SlashCommand) === upload) {
            UploadManager.clearAll(channelId, DraftType.SlashCommand);
        }
    }
}
