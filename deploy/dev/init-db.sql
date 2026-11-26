-- Runs once when the dev Postgres volume is created.
-- The API connects as rdl_api (non-superuser, member of rdl_app) and the
-- worker as rdl_ingest (member of rdl_app and rdl_worker), so row-level
-- security applies to both. Migrations run as the database owner.
CREATE ROLE rdl_app NOLOGIN NOBYPASSRLS;
CREATE ROLE rdl_worker NOLOGIN NOBYPASSRLS;
CREATE ROLE rdl_api LOGIN PASSWORD 'rdl_api_dev' NOSUPERUSER NOBYPASSRLS IN ROLE rdl_app;
CREATE ROLE rdl_ingest LOGIN PASSWORD 'rdl_ingest_dev' NOSUPERUSER NOBYPASSRLS IN ROLE rdl_app, rdl_worker;
CREATE DATABASE rdl;
-- Iceberg REST catalog (Lakekeeper, TD-019): its own database and owner.
CREATE ROLE lakekeeper LOGIN PASSWORD 'lakekeeper_dev' NOSUPERUSER;
CREATE DATABASE lakekeeper OWNER lakekeeper;
