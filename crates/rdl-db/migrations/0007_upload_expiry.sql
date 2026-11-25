-- KI-017: the worker may find and close *expired* upload sessions in any
-- tenant (to delete abandoned staging parts). Nothing else about uploads is
-- visible to it without a tenant scope.
-- Separate SELECT/UPDATE policies: PostgreSQL also checks an UPDATE's new row
-- against SELECT policies, so the SELECT policy must cover the aborted state.
CREATE POLICY upload_sessions_worker_read ON upload_sessions FOR SELECT TO rdl_worker
    USING (status IN ('open', 'aborted') AND expires_at < now());
CREATE POLICY upload_sessions_worker_expire ON upload_sessions FOR UPDATE TO rdl_worker
    USING (status = 'open' AND expires_at < now())
    WITH CHECK (status = 'aborted');
CREATE POLICY upload_parts_worker_expired ON upload_parts FOR SELECT TO rdl_worker
    USING (EXISTS (SELECT 1 FROM upload_sessions s
                    WHERE s.id = upload_parts.session_id AND s.status = 'open' AND s.expires_at < now()));
GRANT SELECT, UPDATE ON upload_sessions TO rdl_worker;
GRANT SELECT ON upload_parts TO rdl_worker;
