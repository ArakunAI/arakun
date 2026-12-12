// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * Copies what changed in a canvas's DO to the D1 index. The DO marks rows dirty as it writes
 * them; this reads the marks, writes each row as it is now (or deletes it when it is gone) and
 * clears the marks that no later write replaced while D1 was answering.
 */
import type { DirtyKind } from "./sql-store";

/** D1 takes up to 100 bound parameters per statement; batches stay well under its limits. */
const BATCH = 80;

interface Mark {
  kind: DirtyKind;
  id: string;
  mark: number;
}

export async function flushToD1(
  sql: SqlStorage,
  db: D1Database,
  canvasId: string,
): Promise<number> {
  const marks = sql.exec("SELECT kind, id, mark FROM dirty").toArray() as unknown as Mark[];
  const stmts: D1PreparedStatement[] = [];
  const c = canvasId;

  for (const m of marks) {
    switch (m.kind) {
      case "frame": {
        const r = sql
          .exec(
            "SELECT id, page, name, kind, x, y, w, h, z, locked, bytes, updated_at, updated_by FROM frames WHERE id = ?",
            m.id,
          )
          .toArray()[0];
        stmts.push(
          r
            ? db
                .prepare(
                  `INSERT INTO frames (canvas_id, id, page_id, name, kind, x, y, w, h, z, locked, bytes, updated_at, updated_by)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                   ON CONFLICT (canvas_id, id) DO UPDATE SET page_id = excluded.page_id, name = excluded.name,
                     kind = excluded.kind, x = excluded.x, y = excluded.y, w = excluded.w, h = excluded.h,
                     z = excluded.z, locked = excluded.locked, bytes = excluded.bytes,
                     updated_at = excluded.updated_at, updated_by = excluded.updated_by`,
                )
                .bind(
                  c,
                  r.id,
                  r.page,
                  r.name,
                  r.kind,
                  r.x,
                  r.y,
                  r.w,
                  r.h,
                  r.z,
                  r.locked,
                  r.bytes,
                  r.updated_at,
                  r.updated_by,
                )
            : db.prepare("DELETE FROM frames WHERE canvas_id = ? AND id = ?").bind(c, m.id),
        );
        break;
      }
      case "page": {
        const r = sql.exec("SELECT id, name, position FROM pages WHERE id = ?", m.id).toArray()[0];
        stmts.push(
          r
            ? db
                .prepare(
                  `INSERT INTO pages (canvas_id, id, name, position) VALUES (?, ?, ?, ?)
                   ON CONFLICT (canvas_id, id) DO UPDATE SET name = excluded.name, position = excluded.position`,
                )
                .bind(c, r.id, r.name, r.position)
            : db.prepare("DELETE FROM pages WHERE canvas_id = ? AND id = ?").bind(c, m.id),
        );
        break;
      }
      case "component": {
        const r = sql
          .exec(
            "SELECT id, name, signature, description, usage, LENGTH(CAST(source AS BLOB)) AS bytes, frame, instances, code, updated_at FROM components WHERE id = ?",
            m.id,
          )
          .toArray()[0];
        stmts.push(
          r
            ? db
                .prepare(
                  `INSERT INTO components (canvas_id, id, name, signature, description, usage, bytes, frame_id, instances, code, updated_at)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                   ON CONFLICT (canvas_id, id) DO UPDATE SET name = excluded.name, signature = excluded.signature,
                     description = excluded.description, usage = excluded.usage, bytes = excluded.bytes,
                     frame_id = excluded.frame_id, instances = excluded.instances, code = excluded.code,
                     updated_at = excluded.updated_at`,
                )
                .bind(
                  c,
                  r.id,
                  r.name,
                  r.signature,
                  r.description,
                  r.usage,
                  r.bytes,
                  r.frame,
                  r.instances,
                  r.code,
                  r.updated_at,
                )
            : db.prepare("DELETE FROM components WHERE canvas_id = ? AND id = ?").bind(c, m.id),
        );
        break;
      }
      case "instance": {
        const r = sql.exec("SELECT * FROM instances WHERE id = ?", m.id).toArray()[0];
        stmts.push(
          r
            ? db
                .prepare(
                  `INSERT INTO component_instances (canvas_id, id, component_id, frame_id, props, created_at)
                   VALUES (?, ?, ?, ?, ?, ?)
                   ON CONFLICT (canvas_id, id) DO UPDATE SET component_id = excluded.component_id,
                     frame_id = excluded.frame_id, props = excluded.props`,
                )
                .bind(c, r.id, r.component, r.frame, r.props, r.created_at)
            : db
                .prepare("DELETE FROM component_instances WHERE canvas_id = ? AND id = ?")
                .bind(c, m.id),
        );
        break;
      }
      case "token": {
        const r = sql.exec("SELECT * FROM tokens WHERE name = ?", m.id).toArray()[0];
        stmts.push(
          r
            ? db
                .prepare(
                  `INSERT INTO tokens (canvas_id, name, type, value, themes, description, position)
                   VALUES (?, ?, ?, ?, ?, ?, ?)
                   ON CONFLICT (canvas_id, name) DO UPDATE SET type = excluded.type, value = excluded.value,
                     themes = excluded.themes, description = excluded.description, position = excluded.position`,
                )
                .bind(c, r.name, r.type, r.value, r.themes, r.description, r.position)
            : db.prepare("DELETE FROM tokens WHERE canvas_id = ? AND name = ?").bind(c, m.id),
        );
        break;
      }
      case "themes": {
        stmts.push(db.prepare("DELETE FROM token_themes WHERE canvas_id = ?").bind(c));
        for (const r of sql.exec("SELECT name, position FROM themes").toArray())
          stmts.push(
            db
              .prepare("INSERT INTO token_themes (canvas_id, name, position) VALUES (?, ?, ?)")
              .bind(c, r.name, r.position),
          );
        break;
      }
      case "guideline": {
        const r = sql.exec("SELECT * FROM guidelines WHERE name = ?", m.id).toArray()[0];
        stmts.push(
          r
            ? db
                .prepare(
                  `INSERT INTO guidelines (canvas_id, name, title, summary, body, updated_at) VALUES (?, ?, ?, ?, ?, ?)
                   ON CONFLICT (canvas_id, name) DO UPDATE SET title = excluded.title, summary = excluded.summary,
                     body = excluded.body, updated_at = excluded.updated_at`,
                )
                .bind(c, r.name, r.title, r.summary, r.body, r.updated_at)
            : db.prepare("DELETE FROM guidelines WHERE canvas_id = ? AND name = ?").bind(c, m.id),
        );
        break;
      }
      case "decision": {
        const r = sql.exec("SELECT * FROM decisions WHERE id = ?", m.id).toArray()[0];
        stmts.push(
          r
            ? db
                .prepare(
                  `INSERT INTO decisions (canvas_id, id, title, body, frame_id, created_at, created_by) VALUES (?, ?, ?, ?, ?, ?, ?)
                   ON CONFLICT (canvas_id, id) DO UPDATE SET title = excluded.title, body = excluded.body,
                     frame_id = excluded.frame_id`,
                )
                .bind(c, r.id, r.title, r.body, r.frame, r.created_at, r.created_by)
            : db.prepare("DELETE FROM decisions WHERE canvas_id = ? AND id = ?").bind(c, m.id),
        );
        break;
      }
    }
  }

  const totals = sql
    .exec(
      `SELECT (SELECT COUNT(*) FROM pages) AS pages, (SELECT COUNT(*) FROM frames) AS frames,
              (SELECT COALESCE(SUM(bytes), 0) FROM frames) AS bytes`,
    )
    .one();
  const meta = Object.fromEntries(
    sql
      .exec("SELECT key, value FROM meta WHERE key IN ('seq', 'name')")
      .toArray()
      .map((r) => [String(r.key), String(r.value)]),
  );
  stmts.push(
    db
      .prepare(
        "UPDATE canvases SET name = ?, seq = ?, page_count = ?, frame_count = ?, bytes = ?, updated_at = ? WHERE id = ?",
      )
      .bind(
        meta.name ?? "",
        Number(meta.seq ?? 0),
        totals.pages,
        totals.frames,
        totals.bytes,
        Date.now(),
        c,
      ),
  );

  for (let i = 0; i < stmts.length; i += BATCH) await db.batch(stmts.slice(i, i + BATCH));

  for (const m of marks)
    sql.exec("DELETE FROM dirty WHERE kind = ? AND id = ? AND mark = ?", m.kind, m.id, m.mark);
  return marks.length;
}
