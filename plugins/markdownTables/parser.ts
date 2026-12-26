interface Table {
    start: number;
    header: boolean;
    align: ("start" | "center" | "end")[];
    rows: string[][];
}

export function parseTables(content: string): Table[] {
    if (!content.includes("|") || !content.includes("\n") || content.includes("||")) return [];

    let fence = "";
    const lines = content.split(/\r\n?|\n/);
    const rows = lines.map(line => {
        if (fence) {
            const closing = line.trim();
            if (closing.startsWith(fence) && [...closing].every(c => c === fence[0])) fence = "";
            return null;
        }
        const opening = /^ {0,3}([\x60]{3,}|~{3,})/.exec(line);
        if (opening) {
            fence = opening[1];
            return null;
        }
        if (/^( {4}|\t)/.test(line)) return null;
        if (!line.includes("|")) return undefined;

        let text = line.trim();
        if (!/(?:^|[^\\])(?:\\\\)*\|/.test(text) && text.split("|").length >= 3) {
            text = text.replace(/\\\|/g, "|");
        }
        const cells: string[] = [];
        let cell = "";
        for (let i = 0; i < text.length; i++) {
            if (text[i] === "\\" && text[i + 1] === "|") {
                cell += "|";
                i++;
            } else if (text[i] === "\\" && text[i + 1] === "\\") {
                cell += "\\\\";
                i++;
            } else if (text[i] === "|") {
                if (i !== 0) cells.push(cell.trim());
                cell = "";
            } else {
                cell += text[i];
            }
        }
        if (cell) cells.push(cell.trim());
        if (cells.length < 2) return undefined;
        return {
            cells,
            outer: text.startsWith("|") && text.endsWith("|"),
            separator: cells.every(value => /^:?-{3,}:?$/.test(value)),
        };
    });

    const tables: Table[] = [];
    for (let start = 0; start < rows.length - 1; start++) {
        const first = rows[start];
        const next = rows[start + 1];
        if (!first || first.separator || !next) continue;
        const header = next.separator;
        if (!header && (!first.outer || first.cells.length < 3)) continue;
        const columns = header ? next.cells : first.cells;
        const table: Table = {
            start,
            header,
            align: columns.map(value => {
                if (!header || !value.endsWith(":")) return "start";
                return value.startsWith(":") ? "center" : "end";
            }),
            rows: [first.cells],
        };
        let cursor = start + (header ? 2 : 1);
        while (cursor < rows.length) {
            const row = rows[cursor];
            if (row) {
                if (row.separator || rows[cursor + 1]?.separator) break;
                if (!header && (!row.outer || row.cells.length < 3)) break;
                table.rows.push(row.cells);
                cursor++;
                continue;
            }
            if (row === null || !header || table.rows.length === 1) break;
            let after = cursor + 1;
            while (after < rows.length && !lines[after].trim()) after++;
            if (!rows[after] || rows[after]?.separator || rows[after + 1]?.separator) break;
            if (lines[cursor].trim()) {
                const last = table.rows[table.rows.length - 1];
                const index = columns.length - 1;
                last[index] = ((last[index] ?? "") + "\n" + lines[cursor].trim()).trim();
            }
            cursor = after;
        }
        if (table.rows.length > 1) {
            tables.push(table);
            start = cursor - 1;
        }
    }
    return tables;
}
