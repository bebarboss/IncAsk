// In-memory multi-table model for `npm run dev:mock` (SPEC_v2 §2, §4.1).
// Cardinality rules match src-tauri/src/document/model.rs `guess_link`.

import type {
  Cardinality,
  ColumnType,
  ImportTableSpec,
  ModelColumn,
  ModelRelationship,
  ModelTable,
  RowBatchResult,
  TableDescription,
  TableFilePreview,
  TableKind,
} from "./types";

type StoreTable = ModelTable & { values: Record<string, string[]> };

const sep = "\u001e";

export function headerSignature(names: string[]): string {
  return names.join(sep);
}

function profile(values: string[]) {
  const vals = values.map((v) => v.trim()).filter(Boolean);
  const set = new Set(vals);
  return { n: vals.length, d: set.size, u: vals.length > 0 && set.size === vals.length };
}

function coverage(many: string[], one: string[]): number {
  const oneSet = new Set(one.map((v) => v.trim()).filter(Boolean));
  const manyVals = many.map((v) => v.trim()).filter(Boolean);
  if (!manyVals.length) return 0;
  return manyVals.filter((v) => oneSet.has(v)).length / manyVals.length;
}

export function guessLink(from: string[], to: string[]): { cardinality: Cardinality; matchRate: number } {
  const a = profile(from);
  const b = profile(to);
  let cardinality: Cardinality;
  if (a.u && b.u) cardinality = "one_to_one";
  else if (a.u && !b.u) cardinality = "one_to_many";
  else if (!a.u && b.u) cardinality = "many_to_one";
  else {
    const fr = a.n === 0 ? 0 : a.d / a.n;
    const tr = b.n === 0 ? 0 : b.d / b.n;
    cardinality = fr > tr ? "one_to_many" : "many_to_one";
  }
  const matchRate =
    cardinality === "one_to_many"
      ? coverage(to, from)
      : cardinality === "one_to_one"
        ? b.n >= a.n
          ? coverage(to, from)
          : coverage(from, to)
        : coverage(from, to);
  return { cardinality, matchRate };
}

function col(name: string, type: ColumnType, sort: number): ModelColumn {
  return { name, displayName: name, type, dateFormat: null, sort };
}

function dto(t: StoreTable): ModelTable {
  const { values, ...rest } = t;
  void values;
  return rest;
}

const SERVICES = ["Internet", "IPTV", "Mobile", "Fixed Line"];

function ticketServices(): string[] {
  const vals = Array.from({ length: 24 }, (_, i) => SERVICES[i % SERVICES.length]);
  vals.push("อื่นๆ");
  return vals;
}

export function createModelStore() {
  let tables: StoreTable[] = [];
  let rels: ModelRelationship[] = [];
  let n = 1;
  const id = () => `m${String(n++).padStart(8, "0")}${Math.random().toString(16).slice(2, 10)}`;

  const need = (tableId: string) => {
    const t = tables.find((x) => x.id === tableId);
    if (!t) throw { code: "not_found", message: "ไม่พบตาราง" };
    return t;
  };
  const taken = (name: string, except = "") =>
    tables.some((t) => t.id !== except && t.name.toLowerCase() === name.toLowerCase());
  const clean = (name: string) => {
    const n = name.trim().replace(/\s+/g, " ");
    if (!n) throw { code: "bad_name", message: "ใส่ชื่อตารางก่อน" };
    if ([...n].length > 80) throw { code: "bad_name", message: "ชื่อตารางยาวได้ไม่เกิน 80 ตัวอักษร" };
    return n;
  };
  const unique = (base: string) => {
    const stem = clean([...base.trim()].slice(0, 80).join(""));
    if (!taken(stem)) return stem;
    for (let i = 2; i < 100; i++) {
      const suffix = ` (${i})`;
      const candidate = `${stem.slice(0, 80 - suffix.length)}${suffix}`;
      if (!taken(candidate)) return candidate;
    }
    throw { code: "name_taken", message: "มีตารางชื่อนี้อยู่แล้ว" };
  };

  function add(
    partial: Omit<StoreTable, "id" | "headerSignature" | "sort" | "boxX" | "boxY" | "collapsed" | "pendingRows"> &
      Partial<Pick<StoreTable, "boxX" | "boxY" | "collapsed" | "pendingRows" | "headerSignature">>,
  ): StoreTable {
    const i = tables.length;
    const t: StoreTable = {
      id: id(),
      name: partial.name,
      kind: partial.kind,
      keyColumn: partial.keyColumn,
      headerSignature: partial.headerSignature ?? headerSignature(partial.columns.map((c) => c.name)),
      boxX: partial.boxX ?? 48 + (i % 3) * 300,
      boxY: partial.boxY ?? 48 + Math.floor(i / 3) * 280,
      collapsed: partial.collapsed ?? false,
      sort: i,
      rowCount: partial.rowCount,
      pendingRows: partial.pendingRows ?? 0,
      columns: partial.columns,
      values: partial.values,
    };
    tables.push(t);
    return t;
  }

  function seed(which: "callcenter" | "noc" | "branch") {
    tables = [];
    rels = [];
    const svcVals = [...SERVICES];
    const tixSvc = ticketServices();
    const tix = add({
      name: "ทิกเก็ต",
      kind: "imported",
      keyColumn: "เลขอินซิเดนต์",
      rowCount: 1284,
      boxX: 48,
      boxY: 48,
      columns: [
        col("เลขอินซิเดนต์", "text", 0),
        col("วันที่แจ้ง", "date", 1),
        col("เซอร์วิส", "text", 2),
        col("หัวข้อ", "text", 3),
        col("รายละเอียดปัญหา", "text", 4),
      ],
      values: {
        "เลขอินซิเดนต์": ["INC0102341", "INC0102342", "INC0102343", "INC0102344", "INC0102345"],
        "วันที่แจ้ง": ["2026-10-01", "2026-10-01", "2026-10-02", "2026-10-02", "2026-10-03"],
        "เซอร์วิส": tixSvc,
        "หัวข้อ": ["เน็ตหลุด", "ภาพกระตุก", "บิลผิด", "ความเร็วต่ำ", "โทรออกไม่ได้"],
        "รายละเอียดปัญหา": ["อินเทอร์เน็ตหลุดทุกคืน", "ดูบอลแล้วภาพค้าง", "บิลสูงกว่าปกติ", "วัดได้ไม่ถึงครึ่ง", "ยกหูแล้วเงียบ"],
      },
    });
    const svc = add({
      name: "เซอร์วิส",
      kind: "reference",
      keyColumn: "รหัส",
      rowCount: 4,
      boxX: 400,
      boxY: 48,
      columns: [col("รหัส", "text", 0), col("ชื่อ", "text", 1)],
      values: {
        "รหัส": ["S1", "S2", "S3", "S4"],
        "ชื่อ": svcVals,
      },
    });
    const link = guessLink(svc.values["ชื่อ"], tix.values["เซอร์วิส"]);
    rels.push({
      id: id(),
      fromTable: svc.id,
      fromCol: "ชื่อ",
      toTable: tix.id,
      toCol: "เซอร์วิส",
      cardinality: link.cardinality,
      matchRate: link.matchRate,
      active: true,
    });
    if (which === "branch") return;
    const tax = add({
      name: "หมวดหมู่",
      kind: "reference",
      keyColumn: "รหัส",
      rowCount: 24,
      boxX: 48,
      boxY: 420,
      columns: [col("รหัส", "text", 0), col("เซอร์วิส", "text", 1), col("หัวข้อหลัก", "text", 2), col("หัวข้อย่อย", "text", 3)],
      values: {
        "รหัส": ["C01", "C02", "C03", "C04"],
        "เซอร์วิส": ["Internet", "Internet", "IPTV", "Mobile"],
        "หัวข้อหลัก": ["การเชื่อมต่อ", "ความเร็ว", "คุณภาพภาพ", "สัญญาณ"],
        "หัวข้อย่อย": ["เน็ตหลุดเป็นช่วง", "Wi-Fi ช้า", "ภาพกระตุก", "สัญญาณอ่อน"],
      },
    });
    const taxLink = guessLink(tax.values["เซอร์วิส"], svc.values["ชื่อ"]);
    rels.push({
      id: id(),
      fromTable: tax.id,
      fromCol: "เซอร์วิส",
      toTable: svc.id,
      toCol: "ชื่อ",
      cardinality: taxLink.cardinality,
      matchRate: taxLink.matchRate,
      active: true,
    });
    if (which === "noc") return;
    const ana = add({
      name: "จัดหมวด",
      kind: "analysis",
      keyColumn: null,
      rowCount: 1200,
      pendingRows: 84,
      boxX: 400,
      boxY: 340,
      columns: [col("เลขอินซิเดนต์", "text", 0), col("หัวข้อหลัก", "text", 1), col("หัวข้อย่อย", "text", 2), col("ความมั่นใจ", "number", 3)],
      values: {
        "เลขอินซิเดนต์": ["INC0102341", "INC0102342", "INC0102343", "INC0102344"],
        "หัวข้อหลัก": ["การเชื่อมต่อ", "คุณภาพภาพ", "บิลและค่าบริการ", "ความเร็ว"],
        "หัวข้อย่อย": ["เน็ตหลุด", "ภาพกระตุก", "ยอดบิลผิด", "Wi-Fi ช้า"],
        "ความมั่นใจ": ["0.91", "0.84", "0.77", "0.66"],
      },
    });
    rels.push({
      id: id(),
      fromTable: ana.id,
      fromCol: "เลขอินซิเดนต์",
      toTable: tix.id,
      toCol: "เลขอินซิเดนต์",
      cardinality: "many_to_one",
      matchRate: 0.93,
      active: true,
    });
  }

  function preview(path: string, sheet: string | null): TableFilePreview {
    const fileName = path.split(/[/\\]/).pop() || "table.csv";
    const service = /service|เซอร์วิส|catalog/i.test(fileName);
    const names = service ? ["รหัส", "ชื่อ"] : ["เลขอินซิเดนต์", "วันที่แจ้ง", "เซอร์วิส", "หัวข้อ", "รายละเอียดปัญหา"];
    const types: ColumnType[] = service ? ["text", "text"] : ["text", "date", "text", "text", "text"];
    const samples = service
      ? [["S1", "S2"], ["Internet", "IPTV"]]
      : [["INC0102401", "INC0102402"], ["2026-11-01", "2026-11-02"], ["Internet", "Mobile"], ["เน็ตหลุด", "สัญญาณอ่อน"], ["หลุดทุกคืน", "ในอาคารสัญญาณหาย"]];
    const columns = names.map((name, i) => ({
      name,
      type: types[i],
      samples: samples[i] ?? [],
    }));
    const sheets = /\.csv$/i.test(fileName) ? ["CSV"] : ["ตุลาคม", "กันยายน"];
    const sheetName = sheet && sheets.includes(sheet) ? sheet : sheets[0];
    const sig = headerSignature(names);
    const matched = tables.find((t) => t.headerSignature === sig);
    const base = service ? "เซอร์วิส" : /incident|ticket|ทิกเก็ต/i.test(fileName) ? "ทิกเก็ต" : fileName.replace(/\.[^.]+$/, "") || "ตาราง";
    return {
      fileName,
      sheets,
      sheet: sheetName,
      columns,
      headerSignature: sig,
      dataRows: service ? 4 : sheetName === "กันยายน" ? 180 : 240,
      matchedTableId: matched?.id ?? null,
      suggestedName: unique(base),
    };
  }

  return {
    clear() {
      tables = [];
      rels = [];
    },
    seed,
    count: () => tables.length,
    list: (): ModelTable[] => tables.map(dto),
    describe(tableId: string): TableDescription {
      const t = need(tableId);
      const width = Math.min(5, Math.max(0, ...t.columns.map((c) => (t.values[c.name] ?? []).length)));
      const sampleRows = Array.from({ length: width }, (_, i) => t.columns.map((c) => (t.values[c.name] ?? [])[i] ?? ""));
      return { table: dto(t), sampleRows };
    },
    preview,
    importTable(spec: ImportTableSpec): Omit<RowBatchResult, "session"> {
      const kind = spec.kind === "imported" || spec.kind === "reference" ? spec.kind : null;
      if (!kind) throw { code: "invalid_kind", message: "ชนิดตารางต้องเป็นข้อมูลหรืออ้างอิง" };
      const name = clean(spec.name);
      if (taken(name)) throw { code: "name_taken", message: "มีตารางชื่อนี้อยู่แล้ว" };
      const previewed = preview(spec.path, spec.sheet);
      const columns = (spec.columns.length ? spec.columns : previewed.columns).map((c, i) =>
        col(c.name, (c.type as ColumnType) || "text", i),
      );
      if (columns.length < 2) throw { code: "bad_header", message: "ต้องมีหัวคอลัมน์อย่างน้อย 2 คอลัมน์" };
      const key = spec.keyColumn?.trim() || null;
      if (key && !columns.some((c) => c.name === key)) throw { code: "bad_key", message: "คอลัมน์คีย์ไม่อยู่ในไฟล์" };
      const values: Record<string, string[]> = {};
      for (const c of columns) {
        const fromPreview = previewed.columns.find((p) => p.name === c.name);
        values[c.name] = fromPreview?.samples ?? [];
      }
      const table = add({
        name,
        kind: kind as TableKind,
        keyColumn: key,
        rowCount: previewed.dataRows,
        columns,
        values,
        headerSignature: headerSignature(columns.map((c) => c.name)),
      });
      return { table: dto(table), rowsNew: previewed.dataRows, rowsDuplicate: 0, rowsInvalid: 0 };
    },
    append(tableId: string, path: string, sheet: string | null): Omit<RowBatchResult, "session"> {
      const t = need(tableId);
      if (t.kind === "analysis") throw { code: "not_data_table", message: "ตารางนี้เป็นผลจัดหมวด — เพิ่มข้อมูลที่ตารางต้นทาง" };
      const previewed = preview(path, sheet);
      if (previewed.headerSignature !== t.headerSignature) {
        throw { code: "header_mismatch", message: "หัวคอลัมน์ไม่ตรงกับตารางนี้ — ตรวจไฟล์เดือนใหม่" };
      }
      const rowsNew = t.keyColumn ? 86 : previewed.dataRows;
      const rowsDuplicate = t.keyColumn ? 12 : 0;
      const rowsInvalid = t.keyColumn ? 3 : 0;
      t.rowCount += rowsNew;
      return { table: dto(t), rowsNew, rowsDuplicate, rowsInvalid };
    },
    rename(tableId: string, name: string): ModelTable {
      const t = need(tableId);
      const next = clean(name);
      if (next !== t.name && taken(next, t.id)) throw { code: "name_taken", message: "มีตารางชื่อนี้อยู่แล้ว" };
      t.name = next;
      return dto(t);
    },
    delete(tableId: string) {
      need(tableId);
      tables = tables.filter((t) => t.id !== tableId);
      rels = rels.filter((r) => r.fromTable !== tableId && r.toTable !== tableId);
    },
    setKey(tableId: string, column: string | null): ModelTable {
      const t = need(tableId);
      const key = column?.trim() || null;
      if (key && !t.columns.some((c) => c.name === key)) throw { code: "no_column", message: "ไม่พบคอลัมน์นี้ในตาราง" };
      t.keyColumn = key;
      return dto(t);
    },
    setBox(tableId: string, x: number, y: number, collapsed: boolean): ModelTable {
      const t = need(tableId);
      if (!Number.isFinite(x) || !Number.isFinite(y)) throw { code: "bad_box", message: "ตำแหน่งกล่องไม่ถูกต้อง" };
      t.boxX = x;
      t.boxY = y;
      t.collapsed = collapsed;
      return dto(t);
    },
    listRels: (): ModelRelationship[] => rels.map((r) => ({ ...r })),
    createRel(fromTable: string, fromCol: string, toTable: string, toCol: string): ModelRelationship {
      if (fromTable === toTable) throw { code: "same_table", message: "ลากไปคอลัมน์ของอีกตาราง" };
      const a = need(fromTable);
      const b = need(toTable);
      if (!a.columns.some((c) => c.name === fromCol) || !b.columns.some((c) => c.name === toCol)) {
        throw { code: "no_column", message: "ไม่พบคอลัมน์นี้ในตาราง" };
      }
      if (rels.some((r) =>
        (r.fromTable === fromTable && r.fromCol === fromCol && r.toTable === toTable && r.toCol === toCol) ||
        (r.fromTable === toTable && r.fromCol === toCol && r.toTable === fromTable && r.toCol === fromCol))) {
        throw { code: "rel_exists", message: "มีเส้นเชื่อมคู่นี้อยู่แล้ว" };
      }
      const g = guessLink(a.values[fromCol] ?? [], b.values[toCol] ?? []);
      const rel: ModelRelationship = {
        id: id(),
        fromTable,
        fromCol,
        toTable,
        toCol,
        cardinality: g.cardinality,
        matchRate: g.matchRate,
        active: true,
      };
      rels.push(rel);
      return { ...rel };
    },
    updateRel(relId: string, cardinality: string | null, active: boolean | null): ModelRelationship {
      if (cardinality == null && active == null) throw { code: "empty_patch", message: "ไม่มีอะไรให้แก้" };
      const rel = rels.find((r) => r.id === relId);
      if (!rel) throw { code: "not_found", message: "ไม่พบเส้นเชื่อม" };
      if (cardinality) {
        if (cardinality !== "one_to_one" && cardinality !== "one_to_many" && cardinality !== "many_to_one") {
          throw { code: "bad_cardinality", message: "ความสัมพันธ์ต้องเป็น 1:1, 1:หลาย หรือ หลาย:1" };
        }
        rel.cardinality = cardinality;
      }
      if (active != null) rel.active = active;
      return { ...rel };
    },
    deleteRel(relId: string) {
      if (!rels.some((r) => r.id === relId)) throw { code: "not_found", message: "ไม่พบเส้นเชื่อม" };
      rels = rels.filter((r) => r.id !== relId);
    },
  };
}
