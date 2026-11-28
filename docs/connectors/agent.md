# On-premises connector agent

Some databases sit behind an institution's firewall, where the platform cannot reach them. The agent is a small program that runs inside that network, next to the databases. It reads them with the platform's own connectors and sends the exports out over HTTPS.

- **Nothing connects in.** The agent only makes outgoing HTTPS calls to the platform. No firewall rule for incoming traffic is needed.
- **The passwords stay inside.** Database hosts, users and passwords are in the agent's configuration only. The platform knows each source by its connection's name.
- **Same rules as direct imports.** Sessions are read-only. Exports are typed Parquet with the deployment's row, byte and time limits. Each run is a new table version with lineage, and every run is audited.

Supported databases: PostgreSQL, MySQL or MariaDB, SQL Server or Azure SQL, and Oracle Database. Oracle needs an agent built with the `oracle` feature and Oracle Instant Client.

## Set it up

1. **Create the agent.** In **Workspace settings → On-premises agents**, give it a name and select **Create agent**. Copy the token: it is shown only once.
2. **Add the connections.** In **Database connections**, choose the database type. Then, under **Where the database is**, choose **Inside our network, through** your agent. Only the name and type are asked for.
3. **Configure and start the agent** on a machine that can reach the databases (below).
4. **Test the connection.** It passes once the agent has called in and reported the tables.

Researchers then import tables, schedule refreshes and run incremental imports as for any other connection.

## Configuration

The agent reads `/etc/rdl-agent/agent.json`. Use `--config FILE` or `RDL_AGENT_CONFIG` to read another file.

```json
{
  "server": "https://rdl.example.org/api",
  "token_file": "/etc/rdl-agent/token",
  "allowed_networks": ["10.20.0.0/16"],
  "sources": [
    {
      "name": "Clinical warehouse",
      "kind": "oracle",
      "host": "dw.hospital.local",
      "port": 1521,
      "database": "CLINPDB",
      "username": "rdl_reader",
      "password_file": "/etc/rdl-agent/clinical.password",
      "tls": "verify_full"
    },
    {
      "name": "Registry",
      "kind": "postgres",
      "host": "10.20.4.7",
      "port": 5432,
      "database": "registry",
      "username": "reader",
      "password_env": "REGISTRY_PASSWORD",
      "tls": "require"
    }
  ]
}
```

| Field | Meaning |
|---|---|
| `server` | The platform address shown on the On-premises agents card. It must be `https://`. |
| `token_file` | The file that holds the agent token. You can set `RDL_AGENT_TOKEN` instead. |
| `allowed_networks` | The private networks the databases are in, as CIDR. Public addresses are always allowed. Loopback, link-local and other private addresses are refused unless they are listed here. |
| `allow_plaintext` | Set to `true` to allow sources with `"tls": "disable"`. The default is `false`. |
| `poll_seconds`, `report_minutes` | How often the agent asks for work (default 10 seconds) and reports tables (default 60 minutes). |
| `sources[].name` | Must be exactly the connection's name in the platform. |
| `sources[].kind` | `postgres`, `mysql`, `sqlserver` or `oracle`. |
| `sources[].database` | The database. For Oracle, the service name. |
| `password_env` / `password_file` | Where the password is. Give exactly one. A password written in the file itself is refused. |
| `tls` | `verify_full` (the default; the certificate must match the host), `require` (encrypted, any certificate) or `disable`. |

Give each source an account that can only read.

## Run it

```sh
rdl-agent --config /etc/rdl-agent/agent.json
```

The agent logs in JSON to standard output. It stops between tasks on SIGTERM or Ctrl-C. Run it as a service, for example with systemd and `Restart=always`. It needs outgoing HTTPS to the platform, and access to the databases.

Build the agent with `cargo build --release -p rdl-agent`. For Oracle, add `--features oracle`, and install Oracle Instant Client 19 or later on the host. The agent loads Instant Client when it starts. For `tcps` with `verify_full`, the database's certificate authority must be in Instant Client's trust store (a wallet).

## What happens on each run

1. A run starts, on demand or on schedule. The platform's worker queues an export task for the agent instead of connecting itself.
2. The agent claims the task. It exports the table, or only the rows after the incremental position, into a Parquet file inside the network.
3. It uploads the file in 16 MiB parts and reports the row count and the new position.
4. The platform assembles the parts and ingests the file like any other run.

If the export fails, the agent sends the reason and it is shown on the import. If no agent picks up a task within a day, the task expires and the import is marked failed. A claimed task that does not finish within six hours also expires.

## Security notes

- The token is stored on the platform only as a SHA-256 hash. Deleting the agent revokes it at once. An agent cannot be deleted while connections still go through it.
- The agent acts as the admin who created it, for as long as that person can manage the organisation's settings. If they lose that role, create a new agent.
- Results are recorded in the name of the person who started the import, exactly as for a direct import.
- The agent follows no redirects, so its token is sent only to the configured server.
- The platform trusts the row count and position the agent reports. Ingestion still reads and checks the file itself.

## Limits

- Reconciliation (comparing counts with the source) is not available through an agent. The platform cannot query the source, and the agent reports tables but not counts.
- The dry-run check in the migration assistant checks that a table was reported. It does not read the table.
- One agent runs one export at a time. Run more agents for more parallel exports.
