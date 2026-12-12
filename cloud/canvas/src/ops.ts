// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * Operations: every change to a canvas is one of these JSON objects. The canvas's Durable
 * Object validates them, applies them in order and numbers them (seq); clients replay the
 * numbered ones to stay in step (see model.ts, which both sides share).
 */
import { z } from "zod";

const id = z.string().min(1).max(64);
const name = z.string().min(1).max(200);
const num = z.number().finite();
const size = z.number().finite().positive().max(100_000);
/** Coordinates and z only need to fit; the canvas is unbounded. */
const coord = num.min(-10_000_000).max(10_000_000);
const z_ = z.number().int().min(-1_000_000_000).max(1_000_000_000);

export const MAX_SOURCE_BYTES = 1_500_000;

const edit = z.object({ find: z.string().min(1), replace: z.string() });
/** All of a patch's text together: more than a whole source is never needed. */
const edits = z
  .array(edit)
  .min(1)
  .max(500)
  .refine(
    (es) => es.reduce((n, e) => n + e.find.length + e.replace.length, 0) <= MAX_SOURCE_BYTES,
    {
      message: `the edits' text together is over ${MAX_SOURCE_BYTES} characters`,
    },
  );

const MAX_PROPS = 100;
const MAX_PROPS_BYTES = 100_000;
/** Instance props are kept per instance and in the op log, so they are bounded too. */
const props = z
  .record(z.string().max(100), z.string().max(MAX_PROPS_BYTES))
  .refine((p) => Object.keys(p).length <= MAX_PROPS, { message: `at most ${MAX_PROPS} props` })
  .refine(
    (p) => Object.entries(p).reduce((n, [k, v]) => n + k.length + v.length, 0) <= MAX_PROPS_BYTES,
    { message: `props together are over ${MAX_PROPS_BYTES} characters` },
  );

const token = z.object({
  name: z.string().min(1).max(200),
  type: z.string().min(1).max(40),
  value: z.string().max(10_000),
  themes: z.record(z.string(), z.string().max(10_000)).optional(),
  description: z.string().max(10_000).nullish(),
});

const geometry = {
  page: id.optional(),
  name,
  x: coord.default(0),
  y: coord.default(0),
  w: size,
  h: size,
  z: z_.optional(),
};

export const opSchema = z.discriminatedUnion("op", [
  z.object({
    op: z.literal("create_frame"),
    id: id.optional(),
    ...geometry,
    html: z.string().default(""),
  }),
  z.object({ op: z.literal("set_html"), frame: id, html: z.string() }),
  z.object({ op: z.literal("patch_html"), frame: id, edits }),
  z.object({ op: z.literal("move"), frame: id, x: coord, y: coord }),
  z.object({ op: z.literal("resize"), frame: id, w: size, h: size }),
  z.object({ op: z.literal("set_page"), frame: id, page: id }),
  z.object({ op: z.literal("set_z"), frame: id, z: z_ }),
  z.object({ op: z.literal("set_name"), frame: id, name }),
  z.object({ op: z.literal("lock"), frame: id, locked: z.boolean() }),
  z.object({ op: z.literal("delete"), frame: id }),

  z.object({
    op: z.literal("create_page"),
    id: id.optional(),
    name,
    index: z.number().int().min(0).optional(),
  }),
  z.object({ op: z.literal("rename_page"), page: id, name }),
  z.object({ op: z.literal("reorder_pages"), order: z.array(id).min(1) }),
  z.object({ op: z.literal("delete_page"), page: id }),

  z.object({
    op: z.literal("upsert_component"),
    id: id.optional(),
    name,
    source: z.string().optional(),
    signature: z.string().max(10_000).nullish(),
    description: z.string().max(100_000).nullish(),
    usage: z.string().max(100_000).nullish(),
    code: z.record(z.string(), z.unknown()).nullish(),
    /** The frame that shows the component itself. */
    frame: id.nullish(),
  }),
  z.object({ op: z.literal("delete_component"), component: id }),
  z.object({
    op: z.literal("insert_instance"),
    id: id.optional(),
    /** Id or name. */
    component: z.string().min(1).max(200),
    frame: id,
    props: props.default({}),
    /** Insert before this text (must occur exactly once); at the end of the body if absent. */
    before: z.string().min(1).optional(),
  }),

  z.object({
    op: z.literal("set_tokens"),
    tokens: z.array(token).max(5_000).default([]),
    themes: z.array(z.string().min(1).max(100)).max(100).optional(),
    remove: z.array(z.string()).optional(),
    /** Drop every token not in `tokens`. */
    replace: z.boolean().optional(),
  }),
  z.object({
    op: z.literal("set_guideline"),
    name: z.string().min(1).max(200),
    title: z.string().max(500).optional(),
    summary: z.string().max(10_000).nullish(),
    body: z.string().max(200_000).nullish(),
    delete: z.boolean().optional(),
  }),
  z.object({
    op: z.literal("save_decision"),
    id: id.optional(),
    title: z.string().min(1).max(500),
    body: z.string().max(200_000),
    frame: id.nullish(),
  }),

  z.object({
    op: z.literal("create_scene_frame"),
    id: id.optional(),
    ...geometry,
    scene: z.string().default(""),
  }),
  z.object({ op: z.literal("set_scene"), frame: id, scene: z.string() }),
]);

export type Op = z.infer<typeof opSchema>;
export type OpInput = z.input<typeof opSchema>;
export type OpName = Op["op"];

/** What a client sends: its ops, its id and the last seq it had seen when it made them. */
export const submitSchema = z.object({
  client: z.string().min(1).max(64).optional(),
  base: z.number().int().min(0).optional(),
  ops: z.array(z.unknown()).min(1).max(1_000),
});

export type OpErrorCode =
  | "invalid"
  | "not_found"
  | "exists"
  | "no_match"
  | "ambiguous"
  | "conflict"
  | "too_large"
  | "wrong_kind"
  /** The canvas is being deleted. */
  | "gone";

export interface OpErrorData {
  index?: number;
  edit?: number;
  frame?: string;
  page?: string;
  component?: string;
  rev?: number;
  html?: string;
}

export class OpError extends Error {
  constructor(
    readonly code: OpErrorCode,
    message: string,
    readonly data: OpErrorData = {},
  ) {
    super(message);
  }
}

/** Parses one op, or throws OpError("invalid") naming the first problem. */
export function parseOp(raw: unknown): Op {
  const r = opSchema.safeParse(raw);
  if (r.success) return r.data;
  const issue = r.error.issues[0];
  const where = issue?.path.length ? `${issue.path.join(".")}: ` : "";
  throw new OpError("invalid", `${where}${issue?.message ?? "invalid op"}`);
}
