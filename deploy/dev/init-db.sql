-- Runs once when the dev Postgres volume is created.
-- The API connects as rdl_api (non-superuser, member of rdl_app) so that
-- row-level security applies; migrations run as the database owner.
CREATE ROLE rdl_app NOLOGIN NOBYPASSRLS;
CREATE ROLE rdl_api LOGIN PASSWORD 'rdl_api_dev' NOSUPERUSER NOBYPASSRLS IN ROLE rdl_app;
CREATE DATABASE rdl;
