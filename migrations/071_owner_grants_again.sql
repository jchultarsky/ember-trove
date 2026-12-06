-- Migration 071: every node's owner holds an Owner grant on it, again.
--
-- Rights on a node are read from `permissions` alone, and the canonical
-- owner's row can't be revoked or rewritten (`guard_canonical_owner`). Yet
-- some nodes made after migration 011 have no row for their owner (on one
-- installation, nodes from March and April 2026). A restore puts back only
-- the rows its archive holds. The lists read ownership from `owner_id`,
-- so those nodes were listed to their owner, and every node route refused
-- them, unless the owner was an admin, whose role passes those checks. An
-- API token carries no role, so it met the refusal (#412, friction entry 5).
--
-- The same statement as 011. It grants nothing the owner did not already
-- read through `owner_id`, and changes no row that exists: a node where
-- the owner holds a lesser grant keeps it. Idempotent.

INSERT INTO permissions (node_id, subject_id, role, granted_by)
SELECT id, owner_id, 'owner'::permission_role, owner_id
FROM nodes
ON CONFLICT (node_id, subject_id) DO NOTHING;
