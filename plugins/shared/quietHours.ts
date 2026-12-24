function toMinutes(value: string) {
    const [h, m] = value.split(":").map(Number);
    return h * 60 + m;
}

export function isQuietNow(from: string, until: string) {
    const start = toMinutes(from);
    const end = toMinutes(until);
    const now = new Date();
    const minutes = now.getHours() * 60 + now.getMinutes();
    return start < end ? minutes >= start && minutes < end : minutes >= start || minutes < end;
}
