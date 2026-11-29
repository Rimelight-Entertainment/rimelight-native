-- Mail inbox registry: which addresses this instance receives and sends as (see src/mail.ts).
-- address is unique and lower-case. The catch-all row is created by the app when the first unmatched mail arrives.

-- ---- 20261128130000_mail
CREATE TABLE `mail_inboxes` (
	`id` text PRIMARY KEY NOT NULL,
	`address` text NOT NULL,
	`display_name` text,
	`kind` text NOT NULL,
	`created_at` integer NOT NULL
);
--> statement-breakpoint
CREATE UNIQUE INDEX `mail_inboxes_address_unique` ON `mail_inboxes` (`address`);
