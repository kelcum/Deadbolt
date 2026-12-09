export function ids(text: string) {
    return text.split(",").map(id => id.trim()).filter(Boolean);
}
