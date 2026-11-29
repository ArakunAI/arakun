// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * A whole canvas as POST /import takes it. A client builds one from a Doop export
 * (doop.ts); big canvases go in parts: the first call carries everything but some frames,
 * later calls (`append`) carry only more frames.
 */
import { z } from "zod";

const id = z.string().min(1).max(64);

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
  source: z.string(),
  updatedAt: z.number().int().optional(),
  updatedBy: z.string().nullish(),
});

/**
 * A component instance placed in a frame, as a row: the frame's HTML already holds its
 * markup (Doop exports it expanded), so loading one never rewrites a frame.
 */
export const bundleInstance = z.object({
  id,
  component: id,
  frame: id,
  props: z.record(z.string(), z.string()).default({}),
});

export const bundleSchema = z.object({
  /** Keep this id (Doop's) instead of making one. */
  id: id.optional(),
  name: z.string().min(1).max(200),
  source: z.string().max(2_000).nullish(),
  webFonts: z.array(z.string()).default([]),
  /** Anything else worth keeping from the origin (Doop's note, counts); stored as JSON. */
  info: z.record(z.string(), z.unknown()).default({}),
  pages: z.array(z.object({ id, name: z.string().min(1).max(200) })).default([]),
  frames: z.array(bundleFrame).default([]),
  /** Rows for instances in this bundle's frames; an append part carries its frames' ones. */
  instances: z.array(bundleInstance).default([]),
  components: z
    .array(
      z.object({
        id: id.optional(),
        name: z.string().min(1).max(200),
        source: z.string().default(""),
        signature: z.string().nullish(),
        description: z.string().nullish(),
        usage: z.string().nullish(),
        code: z.record(z.string(), z.unknown()).nullish(),
        frame: id.nullish(),
        instances: z.number().int().min(0).default(0),
      }),
    )
    .default([]),
  tokens: z
    .array(
      z.object({
        name: z.string().min(1),
        type: z.string().min(1),
        value: z.string(),
        themes: z.record(z.string(), z.string()).default({}),
        description: z.string().nullish(),
      }),
    )
    .default([]),
  themes: z.array(z.string()).default([]),
  guidelines: z
    .array(
      z.object({
        name: z.string().min(1),
        title: z.string().default(""),
        summary: z.string().nullish(),
        body: z.string().nullish(),
      }),
    )
    .default([]),
  decisions: z
    .array(
      z.object({ id: id.optional(), title: z.string(), body: z.string(), frame: id.nullish() }),
    )
    .default([]),
});

export type Bundle = z.infer<typeof bundleSchema>;
export type BundleInput = z.input<typeof bundleSchema>;
export type BundleFrame = z.infer<typeof bundleFrame>;
export type BundleInstance = z.infer<typeof bundleInstance>;

export const importRequest = z.object({
  bundle: bundleSchema.partial({ name: true }).extend({ frames: z.array(bundleFrame).default([]) }),
  /** Continue an import already started: only `bundle.frames` and `bundle.instances` are read. */
  append: id.optional(),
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
