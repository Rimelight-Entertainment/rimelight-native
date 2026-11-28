-- Stored notifications: the in-app inbox the server fills from Personal's own data (see src/tasks/notifications.ts).
-- dedupe_key is unique so a producer that runs again for the same event inserts nothing new.

-- ---- 20261128120000_notifications
CREATE TABLE `notifications` (
	`id` text PRIMARY KEY NOT NULL,
	`user_id` text NOT NULL,
	`kind` text NOT NULL,
	`title` text NOT NULL,
	`body` text DEFAULT '' NOT NULL,
	`route` text,
	`dedupe_key` text NOT NULL,
	`created_at` integer NOT NULL,
	`read_at` integer
);
--> statement-breakpoint
CREATE UNIQUE INDEX `notifications_dedupe_key_unique` ON `notifications` (`dedupe_key`);
--> statement-breakpoint
CREATE INDEX `notifications_user_created_idx` ON `notifications` (`user_id`, `created_at`);
--> statement-breakpoint
-- Per-user settings and profile. timezone is an IANA name such as "Europe/Lisbon"; NULL means UTC.
-- presence: online | away | busy. theme: system | light | dark. language: en | pt. zoom: percent (50-200).
CREATE TABLE `user_settings` (
	`user_id` text PRIMARY KEY NOT NULL,
	`timezone` text,
	`display_name` text,
	`avatar_url` text,
	`presence` text DEFAULT 'online' NOT NULL,
	`theme` text DEFAULT 'system' NOT NULL,
	`language` text DEFAULT 'en' NOT NULL,
	`zoom` integer DEFAULT 100 NOT NULL,
	`notify_tasks` integer DEFAULT true NOT NULL,
	`notify_inbox` integer DEFAULT true NOT NULL,
	`notify_digest` integer DEFAULT true NOT NULL
);
