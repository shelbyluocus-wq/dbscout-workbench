# dbscout-server

DB Scout Workbench（黑猫）的中心服务（局域网内部署）。提供**共享用户账号**与**共享变更日志**，让所有客户端都能看到“是谁改了什么”。

- 单一 SQLite 文件存储（WAL 模式），零外部依赖。
- **修改记录分层保留（默认启用，`DBSCOUT_SERVER_MAX_REVISIONS_PER_TABLE=0`）**：
  - **14 天内**（按东八区自然日）：逐条完整保留。
  - **14 天～180 天（约半年）**：每日凌晨 `02:00` 自动合并为「每日总结」，保留当日初始→最终净变化与全部参与人/次数，仍支持对比与还原。
  - **超过 180 天**：按自然月自动合并为「每月总结」并**永久保留**，仍支持对比与还原；净变化为空的周期保留轻量级记录留痕。
  - 环境变量：`DBSCOUT_SERVER_AUDIT_DETAILED_DAYS=14`、`DBSCOUT_SERVER_AUDIT_DAILY_DAYS=180`、`DBSCOUT_SERVER_COMPACT_TIME=02:00`。
- **只读读取 243 定时备份 + 按表 60 次变化备份**：
  - 自动以只读方式读取 `/home/servbin/dbback`（可通过 `DBSCOUT_SERVER_GM_BACKUP_DIR` 覆盖或设为 `off` 关闭），供黑猫客户端在「备份中心 → 243 服务器备份」按时间点浏览每小时 MySQL 备份并按表/整库一键还原；全程只读，绝不修改或删除原备份文件。
  - 每天凌晨 `01:15`（以及首次启动基线扫描）自动对比配置库最新备份，仅在数据表内容或表结构实际变化时压缩归档到独立目录 `/home/blackcat-server/table-backups/`，每张表最多留存 **60 次变化**（已删表仍保留历史版本可找回）。
  - 环境变量：`DBSCOUT_SERVER_TABLE_BACKUP_DIR=/home/blackcat-server/table-backups`、`DBSCOUT_SERVER_TABLE_BACKUP_MAX_VERSIONS=60`、`DBSCOUT_SERVER_TABLE_BACKUP_TIME=01:15`、`DBSCOUT_SERVER_TABLE_BACKUP_DATABASES`（可选逗号分隔白名单，默认自动匹配含 `cfg`/`config` 且不含 `log` 的配置库）。
- 仅用户名 + 不透明令牌登录，**不存密码**。安全假设：仅限公司局域网内使用，不对外网开放。
- HTTP/JSON 接口，Bearer token 鉴权。
- 独立部署在 `192.168.1.243:8766`（`/home/blackcat-server`），与 GM 服务端（`/home/gmserv`）完全隔离，互不干扰。

## 本地运行

```sh
# 默认监听 0.0.0.0:8765，数据库 ./dbscout-server.sqlite
cargo run -p dbscout-server

# 自定义
DBSCOUT_SERVER_BIND=0.0.0.0:8765 \
DBSCOUT_SERVER_DB=/data/dbscout-server.sqlite \
cargo run -p dbscout-server
```

## 部署到 192.168.1.243（推荐，与 GM 完全隔离）

所有文件和进程均独立位于 `/home/blackcat-server`，绝不修改 `/home/gmserv` 或 GM 进程：

```text
/home/blackcat-server/
├── bin/dbscout-server        # Linux 可执行程序（升级自动保留 .prev 失败回滚）
├── data/dbscout-server.sqlite # 中心库（更新程序时绝不覆盖）
├── backups/                  # 每日 04:00 自动在线热备份（保留 30 天，至少留 7 份）
├── table-backups/            # 每日 01:15 按表变化备份（仅存有变化的表，每表最多 60 次 .sql.gz）
├── scripts/                  # 启停与备份脚本
└── logs/                     # 兼容非 systemd 环境的运行日志
```

### 1. 首次部署或后续升级服务

```sh
# 方式 A：上传源码在 243 上编译、安装开机自启与每日备份并做健康检查
npm run server:deploy

# 方式 B：如果 243 未安装 Rust，可先在其他 Linux 环境编好二进制再直接上传
npm run server:deploy -- --binary /path/to/linux/dbscout-server

# 先演练检查（不连接 243）
npm run server:deploy -- --dry-run
```

> 首次开放内网访问前，请确认 243 防火墙已对局域网放行 `8766/tcp`。

### 2. 从旧机 `192.168.1.193` 无损迁移账号与历史记录

在旧 Windows 机（`192.168.1.193`）的项目目录执行，停止旧服务并导出干净的 SQLite 单文件：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/export-dbscout-server-db.ps1
```

然后将导出的 `dbscout-server.sqlite` 上传迁移到 `243`（默认拒绝覆盖已有非空库，且迁移前会自动备份）：

```sh
npm run server:deploy -- --migrate-db /path/to/dbscout-server.sqlite
```

升级后的黑猫客户端会将保存的旧默认地址 `http://192.168.1.193:8765` 或 `http://192.168.1.243:8765` 更新为 `http://192.168.1.243:8766`。旧库迁移完成后，原账号和登录态可继续使用。

### 3. 日常运维命令

```sh
# 查看 243 服务状态、健康检查、用户/日志数与最近备份
npm run server:deploy -- --status

# 立即触发一次在线热备份
npm run server:deploy -- --backup
```

## 接口

| 方法 | 路径 | 鉴权 | 说明 |
| :--- | :--- | :--- | :--- |
| GET  | `/health` | 无 | 数据库连通性探活，返回 `{"status":"ok"}` |
| POST | `/register` | 无 | `{username, displayName?}` → `{userId, username, displayName, token}`；用户名已存在返回 409 |
| POST | `/login` | 无 | `{username}` → 查到即返回 `{userId, username, displayName, token}`；不存在返回 404 |
| GET  | `/me` | Bearer | 校验令牌、返回当前用户 |
| GET  | `/audit` | Bearer | 全员可见全部变更日志，支持 `connectionId/database/tableName/userId/fromTs/toTs/limit/offset` 查询参数 |
| POST | `/audit` | Bearer | 批量推送审计摘要，按 `clientId` 幂等去重，返回 `{accepted, skipped}` |
| GET  | `/audit/since` | Bearer | 增量拉取（同 `/audit` 查询参数） |
| GET  | `/audit/table-latest` | Bearer | 按表聚合最新修改时间，支持 `database` + `serverKey` / `connectionId`（跨电脑不同本地连接 ID 也能按服务器匹配） |
| GET  | `/external-changes` | Bearer | 查询单表的共享外部（非黑猫）变动节点，支持 `database`/`tableName`/`serverKey`/`limit`/`offset` |
| POST | `/external-changes` | Bearer | 批量推送工作站检测到的非黑猫表变动，自动跨工作站去重并与黑猫审计日志互相核销 |
| GET  | `/backups/gm` | Bearer | 只读扫描 243 定时备份目录（`/home/servbin/dbback`）下的 MySQL `.zip` 备份清单，支持 `database`/`date`/`limit` |
| GET  | `/backups/gm/tables` | Bearer | 解析指定备份 `.zip` 内的全部数据表列表（带元数据缓存） |
| POST | `/backups/gm/extract` | Bearer | 从指定备份 `.zip` 按表（`tables` 非空）或整库（`tables` 为空）提取 SQL 供客户端安全还原 |
| GET  | `/backups/gm/table-history` | Bearer | 查询 243 按表变化备份清单，支持 `database`/`search`/`includeDeleted` |
| GET  | `/backups/gm/table-history/versions` | Bearer | 查询单张表的最多 60 次变化备份版本列表（含已删表标记） |
| POST | `/backups/gm/table-history/extract` | Bearer | 解压并返回指定单表历史版本的完整还原 SQL |
| POST | `/backups/gm/table-history/run` | Bearer | 手动触发一次 243 按表变化备份扫描 |

## 服务端 MCP

设置 `DBSCOUT_MCP_CONFIG` 指向只有服务账号可读的 JSON 文件后，MCP 默认监听 `127.0.0.1:8767`。243 内网部署将 `DBSCOUT_MCP_BIND` 设为 `192.168.1.243:8767`，入口为 `http://192.168.1.243:8767/mcp`。修改监听地址后重启服务，账号和连接配置在下一次请求生效。

243 的 systemd 补充配置见 [blackcat-mcp-243.conf](deploy/blackcat-mcp-243.conf)，位于 `/etc/systemd/system/blackcat-server.service.d/`。将 [mcp-243.example.json](deploy/mcp-243.example.json) 中的占位值替换为实际账号和凭据后，以 `0600` 权限保存在 `/home/blackcat-server/mcp.json`。示例使用现有的 `192.168.1.243:8306`，范围为 `blackcat_mcp_test_8306.release_check`。

能访问该内网地址的电脑可配置 Codex 直连。由管理员给每位操作者签发绑定黑猫账号与 SVN 用户名的令牌，在启动 Codex 的环境里设置 `BLACKCAT_MCP_TOKEN`，然后执行以下命令并打开新会话。

```sh
codex mcp add blackcat --url http://192.168.1.243:8767/mcp --bearer-token-env-var BLACKCAT_MCP_TOKEN
```

也可以在 Codex 的 `config.toml` 中添加以下配置。

```toml
[mcp_servers.blackcat]
url = "http://192.168.1.243:8767/mcp"
bearer_token_env_var = "BLACKCAT_MCP_TOKEN"
```

其他支持 Streamable HTTP 的客户端可使用相同 URL，并在 `Authorization` 请求头中传入 `Bearer <令牌>`。HTTP 地址仅用于可信内网。

令牌为 64 位十六进制随机字符串，与中心服务账号绑定。写入要求客户端的 `canWrite` 和连接的 `writable` 同时为 `true`，并由工具校验主键、旧值和确认参数。写入记录可在黑猫的共享变更记录和 MCP 的 `list_operation_records` 中查看。

结构变更独立授权。客户端的 `schemaConnections` 需要列出连接 ID，且该 ID 也必须出现在其 `connections` 中。连接设置 `schemaWritable: true`，表名仍以连接的 `tables` 白名单为准。`list_connections` 的 `canChangeSchema` 表示有效的结构变更权限。

管理员可在业务配置库的连接上设置 `sharedConfig: true`，将该连接共享给所有已签发 MCP 令牌的账号。共享连接的 `writable` 和 `schemaWritable` 分别控制改单元格和结构变更，表白名单仍需排除系统表。243 当前仅对 `newsg_4cfg` 启用共享。

通过 `preview_schema_change` 预览 `createTable`、`addColumns` 或 `renameColumn`。用相同参数及返回的 `previewToken`、用户确认和 UUID `requestId` 调用 `apply_schema_change`。服务端生成 SQL 并核对结构是否变化，执行前写入审计。执行超时后，按 requestId 查审计和实际表结构，再决定后续操作。现有表追加列必须给出明确默认值。

## 安全说明

仅用户名登录意味着任何知道用户名的人都能登录该账号。本设计面向公司内部局域网、单用户机器场景，请勿暴露到公网。如需更强身份校验，后续可在 `users` 表增加密码哈希并扩展 `/login`。
