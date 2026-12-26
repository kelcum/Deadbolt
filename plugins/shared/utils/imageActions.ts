interface Attachment {
    id: string;
    filename: string;
    url?: string;
    proxy_url?: string;
}

/** Phoenix can omit the clicked attachment ID when opening a message menu. */
export function imageActions(
    files: Attachment[], attachmentId: string | undefined, supported: RegExp,
    id: string, label: string, open: (url: string) => void,
): Equicord.ContextMenuRow[] {
    const images = files.flatMap(file => {
        if (attachmentId && attachmentId !== file.id) return [];
        const url = file.proxy_url ?? file.url;
        if (!supported.test(file.filename) || !url?.startsWith("https://")) return [];
        return [{ id: id + "-" + file.id, label: file.filename, onClick: () => open(url) }];
    });
    if (!images.length) return [];
    if (images.length === 1) return [{ ...images[0], id, label }];
    return [{ id, label, children: images.map((image, i) => ({ ...image, label: (i + 1) + ". " + image.label })) }];
}
