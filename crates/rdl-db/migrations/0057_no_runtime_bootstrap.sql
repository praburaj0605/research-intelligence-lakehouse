-- S3 / KI-048: the first platform owner is no longer claimable through the
-- application role. It is granted by an operator with database owner access
-- (`rdl-api platform-owner <email>`), so a SQL injection as `rdl_app` cannot
-- take the role while there is no owner.
DROP FUNCTION platform_bootstrap_owner();
