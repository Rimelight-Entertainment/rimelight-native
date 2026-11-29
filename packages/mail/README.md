# @rimelight/mail

Shared Cloudflare Workers mail module for Rimelight Space and Rimelight Personal.
It provides the inbox Durable Object, inbound email handling, outbound sending, and the shared types.
Apps implement `MailHost` to map recipients to inboxes and to authorize sending.

Receiving mail works on the Cloudflare Workers Free plan. Sending mail requires Workers Paid.
