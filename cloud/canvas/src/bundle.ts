// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * A whole canvas as POST /import takes it. A client builds one from a Doop export
 * (doop.ts); big canvases go in parts: the first call carries everything but some frames,
 * later calls (`append`) carry only more frames.
 */
import { z } from "zod";
import { MAX_SOURCE_BYTES } from "./ops";

const id = z.string().min(1).max(64);
/** A canvas id is a path segment of every canvas route, so it takes only what they match. */
const canvasId = z.string().regex(/^[A-Za-z0-9_-]{1,64}$/, "letters, digits, _ and - only");
/** A source's bytes are checked again when it loads; characters bound it before that. */
const source = z.string().max(MAX_SOURCE_BYTES);
const text = (max: number) => z.string().max(max);

/** One import request's body; bigger canvases go in parts (doop.ts's chunkFrames). */
export const MAX_IMPORT_BYTES = 32 * 1024 * 1024;
const MAX_FRAMES = 2_000;
const MAX_INSTANCES = 20_000;

export const bundleFrame = z.object({
  id,
  page: id,
  name: z.string().max(200),
  kind: z.enum(["html", "scene"]).default("html"),
  x: z.number().finite(),
  y: z.number().finite(),
  w: z.number().finite().positive(),
  h: z.number().finite().positive(),
  z: z.number().int().optional(),
  source,
  updatedAt: z.number().int().optional(),
  updatedBy: text(200).nullish(),
});

/**
 * A component instance placed in a frame, as a row: the frame's HTML already holds its
 * markup (Doop exports it expanded), so loading one never rewrites a frame.
 */
export const bundleInstance = z.object({
  id,
  component: id,
  frame: id,
  props: z.record(text(100), text(100_000)).default({}),
});

export const bundleSchema = z.object({
  /** Keep this id (Doop's) instead of making one. */
  id: canvasId.optional(),
  name: z.string().min(1).max(200),
  source: z.string().max(2_000).nullish(),
  webFonts: z.array(text(2_000)).max(200).default([]),
  /** Anything else worth keeping from the origin (Doop's note, counts); stored as JSON. */
  info: z
    .record(z.string(), z.unknown())
    .refine((v) => JSON.stringify(v).length <= 100_000, "info is over 100000 characters")
    .default({}),
  pages: z
    .array(z.object({ id, name: z.string().min(1).max(200) }))
    .max(500)
    .default([]),
  frames: z.array(bundleFrame).max(MAX_FRAMES).default([]),
  /** Rows for instances in this bundle's frames; an append part carries its frames' ones. */
  instances: z.array(bundleInstance).max(MAX_INSTANCES).default([]),
  components: z
    .array(
      z.object({
        id: id.optional(),
        name: z.string().min(1).max(200),
        source: source.default(""),
        signature: text(10_000).nullish(),
        description: text(100_000).nullish(),
        usage: text(100_000).nullish(),
        code: z
          .record(z.string(), z.unknown())
          .refine((v) => JSON.stringify(v).length <= MAX_SOURCE_BYTES, "code is too large")
          .nullish(),
        frame: id.nullish(),
        instances: z.number().int().min(0).default(0),
      }),
    )
    .max(2_000)
    .default([]),
  tokens: z
    .array(
      z.object({
        name: z.string().min(1).max(200),
        type: z.string().min(1).max(40),
        value: text(10_000),
        themes: z.record(text(100), text(10_000)).default({}),
        description: text(10_000).nullish(),
      }),
    )
    .max(5_000)
    .default([]),
  themes: z.array(z.string().max(100)).max(100).default([]),
  guidelines: z
    .array(
      z.object({
        name: z.string().min(1).max(200),
        title: z.string().max(500).default(""),
        summary: text(10_000).nullish(),
        body: text(200_000).nullish(),
      }),
    )
    .max(500)
    .default([]),
  decisions: z
    .array(
      z.object({
        id: id.optional(),
        title: text(500),
        body: text(200_000),
        frame: id.nullish(),
      }),
    )
    .max(2_000)
    .default([]),
});

export type Bundle = z.infer<typeof bundleSchema>;
export type BundleInput = z.input<typeof bundleSchema>;
export type BundleFrame = z.infer<typeof bundleFrame>;
export type BundleInstance = z.infer<typeof bundleInstance>;

export const importRequest = z.object({
  bundle: bundleSchema
    .partial({ name: true })
    .extend({ frames: z.array(bundleFrame).max(MAX_FRAMES).default([]) }),
  /** Continue an import already started: only `bundle.frames` and `bundle.instances` are read. */
  append: canvasId.optional(),
  /** Overwrite a canvas that already exists with this id (owner only). */
  replace: z.boolean().default(false),
});

export interface ImportCounts {
  canvas: string;
  pages: number;
  frames: number;
  components: number;
  tokens: number;
  themes: number;
  guidelines: number;
  decisions: number;
  instances: number;
  bytes: number;
}
