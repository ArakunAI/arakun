CREATE TABLE `allowlist` (
	`account_id` text PRIMARY KEY NOT NULL,
	`note` text,
	`created_at` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `assets` (
	`hash` text PRIMARY KEY NOT NULL,
	`content_type` text NOT NULL,
	`bytes` integer NOT NULL,
	`name` text,
	`created_at` integer NOT NULL,
	`created_by` text
);
--> statement-breakpoint
CREATE TABLE `canvases` (
	`id` text PRIMARY KEY NOT NULL,
	`workspace_id` text NOT NULL,
	`name` text NOT NULL,
	`owner_id` text NOT NULL,
	`source` text,
	`seq` integer DEFAULT 0 NOT NULL,
	`page_count` integer DEFAULT 0 NOT NULL,
	`frame_count` integer DEFAULT 0 NOT NULL,
	`bytes` integer DEFAULT 0 NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	FOREIGN KEY (`workspace_id`) REFERENCES `workspaces`(`id`) ON UPDATE no action ON DELETE no action
);
--> statement-breakpoint
CREATE INDEX `canvases_owner` ON `canvases` (`owner_id`);--> statement-breakpoint
CREATE TABLE `component_instances` (
	`id` text NOT NULL,
	`canvas_id` text NOT NULL,
	`component_id` text NOT NULL,
	`frame_id` text NOT NULL,
	`props` text DEFAULT '{}' NOT NULL,
	`created_at` integer NOT NULL,
	PRIMARY KEY(`canvas_id`, `id`)
);
--> statement-breakpoint
CREATE INDEX `instances_component` ON `component_instances` (`canvas_id`,`component_id`);--> statement-breakpoint
CREATE TABLE `components` (
	`id` text NOT NULL,
	`canvas_id` text NOT NULL,
	`name` text NOT NULL,
	`signature` text,
	`description` text,
	`usage` text,
	`bytes` integer DEFAULT 0 NOT NULL,
	`frame_id` text,
	`instances` integer DEFAULT 0 NOT NULL,
	`code` text,
	`updated_at` integer NOT NULL,
	PRIMARY KEY(`canvas_id`, `id`)
);
--> statement-breakpoint
CREATE TABLE `decisions` (
	`id` text NOT NULL,
	`canvas_id` text NOT NULL,
	`title` text NOT NULL,
	`body` text NOT NULL,
	`frame_id` text,
	`created_at` integer NOT NULL,
	`created_by` text,
	PRIMARY KEY(`canvas_id`, `id`)
);
--> statement-breakpoint
CREATE TABLE `frames` (
	`id` text NOT NULL,
	`canvas_id` text NOT NULL,
	`page_id` text NOT NULL,
	`name` text NOT NULL,
	`kind` text NOT NULL,
	`x` real NOT NULL,
	`y` real NOT NULL,
	`w` real NOT NULL,
	`h` real NOT NULL,
	`z` integer NOT NULL,
	`locked` integer DEFAULT false NOT NULL,
	`bytes` integer NOT NULL,
	`updated_at` integer NOT NULL,
	`updated_by` text,
	PRIMARY KEY(`canvas_id`, `id`)
);
--> statement-breakpoint
CREATE INDEX `frames_id` ON `frames` (`id`);--> statement-breakpoint
CREATE INDEX `frames_canvas_page` ON `frames` (`canvas_id`,`page_id`);--> statement-breakpoint
CREATE TABLE `guidelines` (
	`canvas_id` text NOT NULL,
	`name` text NOT NULL,
	`title` text NOT NULL,
	`summary` text,
	`body` text,
	`updated_at` integer NOT NULL,
	PRIMARY KEY(`canvas_id`, `name`)
);
--> statement-breakpoint
CREATE TABLE `pages` (
	`id` text NOT NULL,
	`canvas_id` text NOT NULL,
	`name` text NOT NULL,
	`position` integer NOT NULL,
	PRIMARY KEY(`canvas_id`, `id`)
);
--> statement-breakpoint
CREATE TABLE `permissions` (
	`canvas_id` text NOT NULL,
	`account_id` text NOT NULL,
	`role` text NOT NULL,
	`created_at` integer NOT NULL,
	PRIMARY KEY(`canvas_id`, `account_id`),
	FOREIGN KEY (`canvas_id`) REFERENCES `canvases`(`id`) ON UPDATE no action ON DELETE cascade
);
--> statement-breakpoint
CREATE INDEX `permissions_account` ON `permissions` (`account_id`);--> statement-breakpoint
CREATE TABLE `token_themes` (
	`canvas_id` text NOT NULL,
	`name` text NOT NULL,
	`position` integer NOT NULL,
	PRIMARY KEY(`canvas_id`, `name`)
);
--> statement-breakpoint
CREATE TABLE `tokens` (
	`canvas_id` text NOT NULL,
	`name` text NOT NULL,
	`type` text NOT NULL,
	`value` text NOT NULL,
	`themes` text DEFAULT '{}' NOT NULL,
	`description` text,
	`position` integer NOT NULL,
	PRIMARY KEY(`canvas_id`, `name`)
);
--> statement-breakpoint
CREATE TABLE `versions` (
	`id` text PRIMARY KEY NOT NULL,
	`canvas_id` text NOT NULL,
	`seq` integer NOT NULL,
	`label` text,
	`r2_key` text NOT NULL,
	`bytes` integer NOT NULL,
	`created_at` integer NOT NULL,
	`created_by` text
);
--> statement-breakpoint
CREATE INDEX `versions_canvas` ON `versions` (`canvas_id`,`seq`);--> statement-breakpoint
CREATE TABLE `workspaces` (
	`id` text PRIMARY KEY NOT NULL,
	`name` text NOT NULL,
	`owner_id` text NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL
);
