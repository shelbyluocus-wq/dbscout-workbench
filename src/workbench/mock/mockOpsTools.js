// Rich interactive mock store for Redis & SSH workspaces in browser preview and tests.
// Designed around real game-ops workflows (决胜王座 / jswz cluster & Linux nodes).

const DEFAULT_WHITELIST = ["/home/servbin/jswz_s4/logs", "/home/servbin/jswz_s4/tmp"];

const redisStores = new Map();
const redisHistoryStores = new Map();
const sshFileTrees = new Map();
const sshFileContents = new Map();
const sshCwdBySession = new Map();
const sshTransferQueue = [];
let transferSeq = 1;

function clone(value) {
  return value === undefined ? undefined : JSON.parse(JSON.stringify(value));
}

function formatBytes(bytes) {
  const value = Number(bytes) || 0;
  if (value >= 1024 * 1024) return `${(value / 1024 / 1024).toFixed(2)} MB`;
  if (value >= 1024) return `${(value / 1024).toFixed(2)} KB`;
  return `${Math.max(0, Math.round(value))} B`;
}

function initRedisSeed(connectionId) {
  if (redisStores.has(connectionId)) return;
  const isOversea = connectionId === "demo-redis-oversea";
  const keys = [
    {
      key: "player:profile:100842",
      type: "hash",
      ttl: 6420,
      bytes: 1840,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7001",
      value: {
        uid: "100842",
        nickname: "炽羽长风",
        level: "88",
        power: "4289150",
        guild_id: "4001",
        lineup: JSON.stringify({
          formation: "3-2",
          captain: 1007,
          heroes: [
            { id: 1007, star: 12, weapon: 24, power: 1120400 },
            { id: 1019, star: 11, weapon: 20, power: 980200 },
            { id: 1031, star: 10, weapon: 18, power: 845100 },
          ],
          spirit: { id: 3004, level: 45 },
        }),
        vip_info: JSON.stringify({ tier: 9, exp: 48200, nextExp: 60000, privilege: ["auto_raid", "extra_arena"] }),
        last_login: "2026-12-17 09:41:12",
      },
    },
    {
      key: "rank:arena:season_12",
      type: "zset",
      ttl: 172800,
      bytes: 6420,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7002",
      value: [
        { member: "uid:100842:炽羽长风", score: "4289" },
        { member: "uid:100315:霜刃微凉", score: "4195" },
        { member: "uid:101104:星落长空", score: "4102" },
        { member: "uid:100089:夜影猫神", score: "3988" },
        { member: "uid:102401:苍穹破晓", score: "3870" },
        { member: "uid:100917:踏月留香", score: "3794" },
      ],
    },
    {
      key: "guild:war:4001:state",
      type: "string",
      ttl: 3580,
      bytes: 920,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7001",
      value: JSON.stringify({
        guildId: 4001,
        guildName: "天启骑士团",
        round: 4,
        phase: "battle",
        fortresses: [
          { id: "F1", owner: 4001, hp: 82400, maxHp: 100000 },
          { id: "F2", owner: 4008, hp: 41200, maxHp: 100000 },
        ],
        updatedAt: 1797471790,
      }, null, 2),
    },
    {
      key: "cache:snapshot:world_boss_s4",
      type: "hash",
      ttl: 900,
      bytes: 5033164,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7003",
      largePreview: {
        truncated: true,
        totalCount: 18420,
        previewCount: 50,
        memoryHuman: "4.80 MB",
        message: "慢连接且 Key 超过 2MB，默认只加载安全预览并锁定编辑",
      },
      value: {
        boss_id: "90012",
        hp_remain: "1842900120",
        participants: "18420",
        top_damage_1: JSON.stringify({ uid: 100842, damage: 94210000 }),
        top_damage_2: JSON.stringify({ uid: 100315, damage: 88940000 }),
      },
    },
    {
      key: "cfg:hotfix:v214",
      type: "ReJSON-RL",
      ttl: -1,
      bytes: 1240,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7002",
      value: {
        version: "2.14.8",
        enabled: true,
        switches: {
          cross_guild_war: true,
          double_drop_rate: 2.0,
          maintenance_notice: false,
        },
        blacklisted_uids: [990121, 990448],
      },
    },
    {
      key: "mail:queue:broadcast",
      type: "list",
      ttl: 43200,
      bytes: 2150,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7001",
      value: [
        JSON.stringify({ mailId: 88101, title: "4区周末双倍掉落开启", reward: [[1001, 500], [2004, 10]] }),
        JSON.stringify({ mailId: 88102, title: "公会战第4轮结算奖励", reward: [[1002, 200]] }),
        JSON.stringify({ mailId: 88103, title: "版本热更补偿邮件", reward: [[1001, 300]] }),
      ],
    },
    {
      key: "activity:double_drop:claimed",
      type: "set",
      ttl: 28800,
      bytes: 480,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7003",
      value: ["100842", "100315", "101104", "100089", "102401"],
    },
    {
      key: "battle:events:s4",
      type: "stream",
      ttl: -1,
      bytes: 1620,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7002",
      value: [
        { id: "1797471701000-0", fields: { type: "boss_kill", uid: "100842", stage: "18-40", costMs: "14200" } },
        { id: "1797471745000-0", fields: { type: "arena_challenge", attacker: "100315", defender: "100842", win: "0" } },
      ],
    },
    {
      key: "session:token:100842",
      type: "string",
      ttl: 1840,
      bytes: 192,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7001",
      value: "tk_live_4f91a8c20d7e4b629c81a31e90d11c48",
    },
    {
      key: "lock:pay_order:202612170091",
      type: "string",
      ttl: 45,
      bytes: 128,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7003",
      value: "locked_by_gateway_02",
    },
    {
      key: "player:profile:100315",
      type: "hash",
      ttl: 5100,
      bytes: 1410,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7002",
      value: { uid: "100315", nickname: "霜刃微凉", level: "87", power: "4195000", guild_id: "4008" },
    },
    {
      key: "rank:guild_power:s4",
      type: "zset",
      ttl: -1,
      bytes: 3120,
      node: isOversea ? "10.88.12.9:6379" : "192.168.1.243:7001",
      value: [
        { member: "guild:4001:天启骑士团", score: "128400000" },
        { member: "guild:4008:霜月同盟", score: "119200000" },
        { member: "guild:4012:破晓之翼", score: "104650000" },
      ],
    },
  ];
  redisStores.set(connectionId, keys);

  const now = Date.now();
  redisHistoryStores.set(connectionId, [
    {
      index: 3,
      time: now - 14 * 60 * 1000,
      key: "player:profile:100842",
      type: "hash",
      ttl: 6500,
      action: "modify",
      valueText: JSON.stringify({
        uid: "100842",
        nickname: "炽羽长风",
        level: "87",
        power: "4150200",
        guild_id: "4001",
      }, null, 2),
    },
    {
      index: 2,
      time: now - 52 * 60 * 1000,
      key: "cfg:hotfix:v214",
      type: "ReJSON-RL",
      ttl: -1,
      action: "modify",
      valueText: JSON.stringify({
        version: "2.14.7",
        enabled: true,
        switches: { cross_guild_war: true, double_drop_rate: 1.5, maintenance_notice: false },
      }, null, 2),
    },
    {
      index: 1,
      time: now - 3 * 60 * 60 * 1000,
      key: "temp:gm_test_reward_s4",
      type: "string",
      ttl: 600,
      action: "delete",
      valueText: "{\"rewardId\":1001,\"count\":500}",
    },
  ]);
}

export function getMockRedisConnectionMeta(connectionId) {
  const isOversea = connectionId === "demo-redis-oversea";
  return {
    mode: isOversea ? "single" : "cluster",
    nodes: isOversea
      ? ["10.88.12.9:6379"]
      : ["192.168.1.243:7001", "192.168.1.243:7002", "192.168.1.243:7003"],
    slowLink: isOversea,
    usedMemoryHuman: isOversea ? "312.40 MB" : "1.24 GB",
    totalKeys: isOversea ? 4120 : 18420,
  };
}

export function scanMockRedisKeys(connectionId, { pattern = "*", limit = 50, typeFilter = "all" } = {}) {
  initRedisSeed(connectionId);
  const items = redisStores.get(connectionId) || [];
  const raw = String(pattern || "*").trim();
  const normalizedFilter = String(typeFilter || "all").trim().toLowerCase();
  const matchesType = (itemType) => {
    if (!normalizedFilter || normalizedFilter === "all") return true;
    const lowerType = String(itemType || "").toLowerCase();
    if (normalizedFilter === "rejson-rl" || normalizedFilter === "json") {
      return lowerType === "rejson-rl" || lowerType === "json";
    }
    return lowerType === normalizedFilter;
  };
  const filteredByType = items.filter((item) => matchesType(item.type));

  if (!raw || raw === "*") {
    return filteredByType.slice(0, limit).map((item) => ({
      key: item.key,
      type: item.type,
      ttl: item.ttl,
      bytes: item.bytes,
      memoryHuman: formatBytes(item.bytes),
      node: item.node,
    }));
  }

  let matched;
  if (raw.includes("*") || raw.includes("?")) {
    const escaped = raw
      .replace(/[.+^${}()|[\]\\]/g, "\\$&")
      .replace(/\*/g, ".*")
      .replace(/\?/g, ".");
    const regex = new RegExp(`^${escaped}$`, "i");
    matched = filteredByType.filter((item) => regex.test(item.key));
  } else {
    const lowerRaw = raw.toLowerCase();
    const rank = (key) => {
      if (key === raw) return 0;
      const lowerKey = key.toLowerCase();
      if (lowerKey === lowerRaw) return 1;
      if (key.startsWith(raw)) return 2;
      if (lowerKey.startsWith(lowerRaw)) return 3;
      if (key.includes(raw)) return 4;
      if (lowerKey.includes(lowerRaw)) return 5;
      return 6;
    };
    matched = filteredByType
      .filter((item) => item.key.toLowerCase().includes(lowerRaw))
      .sort((a, b) => rank(a.key) - rank(b.key));
  }
  return matched.slice(0, limit).map((item) => ({
    key: item.key,
    type: item.type,
    ttl: item.ttl,
    bytes: item.bytes,
    memoryHuman: formatBytes(item.bytes),
    node: item.node,
  }));
}

export function getMockRedisKeyDetail(connectionId, key) {
  initRedisSeed(connectionId);
  const items = redisStores.get(connectionId) || [];
  const entry = items.find((item) => item.key === key);
  if (!entry) return null;
  if (entry.largePreview) {
    return {
      key: entry.key,
      type: entry.type,
      ttl: entry.ttl,
      value: clone(entry.value),
      editable: false,
      preview: clone(entry.largePreview),
    };
  }
  return {
    key: entry.key,
    type: entry.type,
    ttl: entry.ttl,
    value: clone(entry.value),
    editable: true,
    preview: {
      truncated: false,
      memoryHuman: formatBytes(entry.bytes),
    },
  };
}

function stringifyHistoryValue(value) {
  if (value == null) return "";
  if (typeof value === "string") return value;
  return JSON.stringify(value, null, 2);
}

export function getMockRedisHistories(connectionId) {
  initRedisSeed(connectionId);
  return clone(redisHistoryStores.get(connectionId) || []);
}

function pushMockRedisHistory(connectionId, entry, action) {
  const histories = redisHistoryStores.get(connectionId) || [];
  const nextIndex = (histories[0]?.index || 0) + 1;
  histories.unshift({
    index: nextIndex,
    time: Date.now(),
    key: entry.key,
    type: entry.type,
    ttl: entry.ttl,
    action,
    valueText: stringifyHistoryValue(entry.value),
  });
  redisHistoryStores.set(connectionId, histories);
}

export function saveMockRedisKey(connectionId, { key, type, value, ttl = -1, recordHistory = true }) {
  initRedisSeed(connectionId);
  const items = redisStores.get(connectionId) || [];
  const existing = items.find((item) => item.key === key);
  if (existing) {
    if (recordHistory) pushMockRedisHistory(connectionId, existing, "modify");
    existing.type = type;
    existing.value = clone(value);
    existing.ttl = Number.isInteger(Number(ttl)) ? Number(ttl) : -1;
    existing.bytes = Math.max(64, stringifyHistoryValue(value).length * 2);
    delete existing.largePreview;
  } else {
    items.unshift({
      key,
      type,
      ttl: Number.isInteger(Number(ttl)) ? Number(ttl) : -1,
      bytes: Math.max(64, stringifyHistoryValue(value).length * 2),
      node: getMockRedisConnectionMeta(connectionId).nodes[0],
      value: clone(value),
    });
  }
  return getMockRedisKeyDetail(connectionId, key);
}

export function deleteMockRedisKey(connectionId, key) {
  initRedisSeed(connectionId);
  const items = redisStores.get(connectionId) || [];
  const index = items.findIndex((item) => item.key === key);
  if (index >= 0) {
    const [removed] = items.splice(index, 1);
    pushMockRedisHistory(connectionId, removed, "delete");
    return 1;
  }
  return 0;
}

const EXPECTED_COLLECTION_TYPES = {
  hash_set: "hash",
  hash_del: "hash",
  zset_set: "zset",
  zset_del: "zset",
  list_set: "list",
  list_push: "list",
  list_del: "list",
  set_add: "set",
  set_replace: "set",
  set_del: "set",
};

export function mutateMockRedisItem(connectionId, request = {}) {
  initRedisSeed(connectionId);
  const items = redisStores.get(connectionId) || [];
  const key = String(request.key || "").trim();
  if (!key) throw new Error("Key 名称不能为空");
  const operation = String(request.operation || "").trim();
  if (!operation) throw new Error("不支持的 Redis 条目操作");

  const entryIndex = items.findIndex((item) => item.key === key);
  if (entryIndex < 0) throw new Error(`Key "${key}" 不存在或已过期`);
  const entry = items[entryIndex];
  const expectedType = EXPECTED_COLLECTION_TYPES[operation];
  if (expectedType && entry.type !== expectedType) {
    throw new Error(`Key "${key}" 类型已变更为 ${entry.type}，请刷新后重试`);
  }

  let message;
  let removedEntry = false;
  let addedCountDelta = 0;

  if (operation === "hash_set") {
    const field = request.field != null ? String(request.field) : "";
    if (!field) throw new Error("字段名不能为空");
    const value = request.value != null ? String(request.value) : "";
    const oldField = request.oldField != null ? String(request.oldField) : null;
    const existed = Object.prototype.hasOwnProperty.call(entry.value, field);
    entry.value[field] = value;
    if (!existed) addedCountDelta += 1;
    if (oldField !== null && oldField !== field && Object.prototype.hasOwnProperty.call(entry.value, oldField)) {
      delete entry.value[oldField];
      addedCountDelta -= 1;
    }
    if (Object.keys(entry.value).length === 0) removedEntry = true;
  } else if (operation === "hash_del") {
    const field = request.field != null ? String(request.field) : "";
    if (!field) throw new Error("要删除的字段名不能为空");
    if (Object.prototype.hasOwnProperty.call(entry.value, field)) {
      delete entry.value[field];
      addedCountDelta -= 1;
    }
    if (Object.keys(entry.value).length === 0 && !entry.largePreview?.truncated) {
      removedEntry = true;
    }
  } else if (operation === "zset_set") {
    const member = request.member != null ? String(request.member) : "";
    if (!member) throw new Error("成员名不能为空");
    const scoreRaw = String(request.score ?? "0").trim() || "0";
    const parsedScore = Number(scoreRaw);
    if (!Number.isFinite(parsedScore)) throw new Error("分值 Score 必须是合法数字");
    const oldMember = request.oldMember != null ? String(request.oldMember) : null;
    if (oldMember !== null && oldMember !== member) {
      const oldIdx = entry.value.findIndex((row) => row.member === oldMember);
      if (oldIdx >= 0) {
        entry.value.splice(oldIdx, 1);
        addedCountDelta -= 1;
      }
    }
    const existingRow = entry.value.find((row) => row.member === member);
    if (existingRow) {
      existingRow.score = scoreRaw;
    } else {
      entry.value.push({ member, score: scoreRaw });
      addedCountDelta += 1;
    }
    entry.value.sort((a, b) => Number(a.score) - Number(b.score));
  } else if (operation === "zset_del") {
    const member = request.member != null ? String(request.member) : "";
    if (!member) throw new Error("要删除的成员名不能为空");
    const idx = entry.value.findIndex((row) => row.member === member);
    if (idx >= 0) {
      entry.value.splice(idx, 1);
      addedCountDelta -= 1;
    }
    if (entry.value.length === 0 && !entry.largePreview?.truncated) {
      removedEntry = true;
    }
  } else if (operation === "list_set") {
    const index = Number(request.index);
    if (!Number.isInteger(index) || index < 0) throw new Error("List 索引必须是非负整数");
    if (index >= entry.value.length) throw new Error("列表索引已越界，可能已被其他端修改，请刷新后重试");
    if (request.oldValue !== undefined && request.oldValue !== null && entry.value[index] !== String(request.oldValue)) {
      throw new Error("列表该位置内容已变化，请刷新后再修改");
    }
    entry.value[index] = request.value != null ? String(request.value) : "";
  } else if (operation === "list_push") {
    const value = request.value != null ? String(request.value) : "";
    const pos = String(request.position || "tail").trim() || "tail";
    if (pos !== "head" && pos !== "tail") throw new Error("List 插入方向仅支持 head 或 tail");
    if (pos === "head") entry.value.unshift(value);
    else entry.value.push(value);
    addedCountDelta += 1;
  } else if (operation === "list_del") {
    const index = Number(request.index);
    if (!Number.isInteger(index) || index < 0) throw new Error("List 索引必须是非负整数");
    if (request.oldValue === undefined || request.oldValue === null) {
      throw new Error("删除 List 元素需要提供当前值校验");
    }
    if (index >= entry.value.length) throw new Error("列表索引已越界，可能已被其他端修改，请刷新后重试");
    if (entry.value[index] !== String(request.oldValue)) {
      throw new Error("列表该位置内容已变化，请刷新后再修改");
    }
    entry.value.splice(index, 1);
    addedCountDelta -= 1;
    if (entry.value.length === 0 && !entry.largePreview?.truncated) {
      removedEntry = true;
    }
  } else if (operation === "set_add") {
    const member = request.member != null ? String(request.member) : "";
    if (!member) throw new Error("成员名不能为空");
    if (entry.value.includes(member)) {
      message = "该成员已存在于 Set 中";
    } else {
      entry.value.push(member);
      addedCountDelta += 1;
    }
  } else if (operation === "set_replace") {
    const oldMember = request.oldMember != null ? String(request.oldMember) : "";
    const member = request.member != null ? String(request.member) : "";
    if (!oldMember) throw new Error("原成员名不能为空");
    if (!member) throw new Error("新成员名不能为空");
    if (oldMember !== member) {
      const oldIdx = entry.value.indexOf(oldMember);
      const hasNew = entry.value.includes(member);
      if (oldIdx >= 0 && !hasNew) {
        entry.value[oldIdx] = member;
      } else {
        if (oldIdx >= 0) {
          entry.value.splice(oldIdx, 1);
          addedCountDelta -= 1;
        }
        if (!hasNew) {
          entry.value.push(member);
          addedCountDelta += 1;
        }
      }
    }
  } else if (operation === "set_del") {
    const member = request.member != null ? String(request.member) : "";
    if (!member) throw new Error("要删除的成员名不能为空");
    const idx = entry.value.indexOf(member);
    if (idx >= 0) {
      entry.value.splice(idx, 1);
      addedCountDelta -= 1;
    }
    if (entry.value.length === 0 && !entry.largePreview?.truncated) {
      removedEntry = true;
    }
  } else if (operation === "set_ttl") {
    const ttl = Number(request.ttl);
    if (!Number.isInteger(ttl) || ttl < -1) throw new Error("TTL 必须是 -1 或非负整数秒");
    if (ttl === 0) {
      removedEntry = true;
    } else {
      entry.ttl = ttl;
    }
  } else {
    throw new Error("不支持的 Redis 条目操作");
  }

  if (removedEntry) {
    items.splice(entryIndex, 1);
    return {
      keyDeleted: true,
      detail: null,
      message: "该 Key 已无剩余元素或已过期，已从 Redis 移除",
    };
  }

  if (!entry.largePreview?.truncated) {
    entry.bytes = Math.max(64, stringifyHistoryValue(entry.value).length * 2);
  } else if (request.safePreview === false) {
    delete entry.largePreview;
    entry.bytes = Math.max(64, stringifyHistoryValue(entry.value).length * 2);
  } else if (addedCountDelta !== 0) {
    entry.largePreview.totalCount = Math.max(0, (entry.largePreview.totalCount || 0) + addedCountDelta);
    const loadedCount = Array.isArray(entry.value) ? entry.value.length : Object.keys(entry.value).length;
    entry.largePreview.previewCount = loadedCount;
  }

  const detail = getMockRedisKeyDetail(connectionId, key);
  return {
    keyDeleted: false,
    detail,
    message,
  };
}

export function analyzeMockRedisMemory(connectionId, pattern = "*") {
  initRedisSeed(connectionId);
  const matched = scanMockRedisKeys(connectionId, { pattern, limit: 100 });
  const usages = matched
    .sort((a, b) => b.bytes - a.bytes)
    .map((item) => ({
      key: item.key,
      node: item.node,
      bytes: item.bytes,
      human: item.memoryHuman,
    }));
  const meta = getMockRedisConnectionMeta(connectionId);
  return {
    usages,
    summary: {
      scanned: meta.totalKeys,
      nodes: meta.nodes.length,
      usageErrors: 0,
    },
  };
}

export function getMockRedisServerStatus(connectionId) {
  initRedisSeed(connectionId);
  const meta = getMockRedisConnectionMeta(connectionId);
  const isOversea = connectionId === "demo-redis-oversea";
  return {
    connected: true,
    mode: meta.mode,
    nodes: meta.nodes,
    warnings: isOversea ? ["跨区链路平均延迟 148 ms，已开启大 Key 安全预览保护"] : [],
    info: {
      redis_version: isOversea ? "6.2.14" : "7.2.5",
      os: "Linux 5.14.0-427.el9.x86_64",
      process_id: isOversea ? "18422" : "24910",
      uptime_in_days: isOversea ? "42" : "118",
      used_memory_human: meta.usedMemoryHuman,
      used_memory_peak_human: isOversea ? "488.20 MB" : "1.86 GB",
      used_memory_lua_human: "4.12 MB",
      mem_fragmentation_ratio: "1.08",
      connected_clients: isOversea ? "36" : "214",
      blocked_clients: "0",
      total_connections_received: isOversea ? "18420" : "492810",
      total_commands_processed: isOversea ? "9820410" : "842910421",
      instantaneous_ops_per_sec: isOversea ? "412" : "6840",
      keyspace_hits: "612049100",
      keyspace_misses: "18420100",
      evicted_keys: "0",
      expired_keys: "194021",
      maxmemory_policy: "volatile-lru",
      cluster_enabled: meta.mode === "cluster" ? "1" : "0",
    },
    keyspace: meta.nodes.map((node, idx) => ({
      node,
      db: "db0",
      keys: isOversea ? 4120 : [6240, 6110, 6070][idx] || 6000,
      expires: isOversea ? 2910 : [4810, 4690, 4520][idx] || 4000,
      avgTtl: 18420000 + idx * 1240000,
    })),
  };
}

// ── SSH Mock Data ──────────────────────────────────────────────────────────

function initSshSeed(connectionId) {
  if (sshFileTrees.has(connectionId)) return;
  const dirs = {
    "/": [
      { name: "home", path: "/home", isDirectory: true, size: 0, mtime: "2026-12-16 14:20" },
      { name: "etc", path: "/etc", isDirectory: true, size: 0, mtime: "2026-11-02 09:10" },
      { name: "var", path: "/var", isDirectory: true, size: 0, mtime: "2026-12-10 11:04" },
    ],
    "/home": [
      { name: "servbin", path: "/home/servbin", isDirectory: true, size: 0, mtime: "2026-12-17 09:15" },
    ],
    "/home/servbin": [
      { name: "jswz_s4", path: "/home/servbin/jswz_s4", isDirectory: true, size: 0, mtime: "2026-12-17 09:30" },
      { name: "dbback", path: "/home/servbin/dbback", isDirectory: true, size: 0, mtime: "2026-12-17 09:00" },
      { name: "tools", path: "/home/servbin/tools", isDirectory: true, size: 0, mtime: "2026-12-12 18:10" },
    ],
    "/home/servbin/jswz_s4": [
      { name: "config", path: "/home/servbin/jswz_s4/config", isDirectory: true, size: 0, mtime: "2026-12-17 09:18" },
      { name: "logs", path: "/home/servbin/jswz_s4/logs", isDirectory: true, size: 0, mtime: "2026-12-17 09:42" },
      { name: "scripts", path: "/home/servbin/jswz_s4/scripts", isDirectory: true, size: 0, mtime: "2026-12-15 20:05" },
      { name: "tmp", path: "/home/servbin/jswz_s4/tmp", isDirectory: true, size: 0, mtime: "2026-12-16 22:00" },
      { name: "gameserver", path: "/home/servbin/jswz_s4/gameserver", isDirectory: false, size: 48291040, mtime: "2026-12-16 19:40" },
      { name: "version.txt", path: "/home/servbin/jswz_s4/version.txt", isDirectory: false, size: 128, mtime: "2026-12-17 09:10" },
    ],
    "/home/servbin/jswz_s4/config": [
      { name: "server_s4.json", path: "/home/servbin/jswz_s4/config/server_s4.json", isDirectory: false, size: 1482, mtime: "2026-12-17 09:12" },
      { name: "redis_cluster.yml", path: "/home/servbin/jswz_s4/config/redis_cluster.yml", isDirectory: false, size: 684, mtime: "2026-12-14 16:30" },
      { name: "open_plan_whitelist.json", path: "/home/servbin/jswz_s4/config/open_plan_whitelist.json", isDirectory: false, size: 920, mtime: "2026-12-16 11:22" },
    ],
    "/home/servbin/jswz_s4/logs": [
      { name: "game_s4.log", path: "/home/servbin/jswz_s4/logs/game_s4.log", isDirectory: false, size: 8429102, mtime: "2026-12-17 09:43" },
      { name: "battle_error.log", path: "/home/servbin/jswz_s4/logs/battle_error.log", isDirectory: false, size: 42190, mtime: "2026-12-17 09:38" },
      { name: "pay_callback.log", path: "/home/servbin/jswz_s4/logs/pay_callback.log", isDirectory: false, size: 318400, mtime: "2026-12-17 09:41" },
    ],
    "/home/servbin/jswz_s4/scripts": [
      { name: "restart_s4.sh", path: "/home/servbin/jswz_s4/scripts/restart_s4.sh", isDirectory: false, size: 812, mtime: "2026-12-15 20:05" },
      { name: "hotfix_reload.sh", path: "/home/servbin/jswz_s4/scripts/hotfix_reload.sh", isDirectory: false, size: 540, mtime: "2026-12-11 14:20" },
    ],
    "/home/servbin/jswz_s4/tmp": [],
    "/home/servbin/dbback": [
      { name: "newsg_4cfg_20261217_0900.sql.gz", path: "/home/servbin/dbback/newsg_4cfg_20261217_0900.sql.gz", isDirectory: false, size: 12489120, mtime: "2026-12-17 09:00" },
    ],
    "/home/servbin/tools": [
      { name: "check_ports.sh", path: "/home/servbin/tools/check_ports.sh", isDirectory: false, size: 420, mtime: "2026-12-01 10:00" },
    ],
    "/etc": [
      { name: "supervisor", path: "/etc/supervisor", isDirectory: true, size: 0, mtime: "2026-11-02 09:10" },
    ],
    "/etc/supervisor": [],
    "/var": [
      { name: "log", path: "/var/log", isDirectory: true, size: 0, mtime: "2026-12-10 11:04" },
    ],
    "/var/log": [],
  };
  sshFileTrees.set(connectionId, dirs);

  const files = {
    "/home/servbin/jswz_s4/version.txt": "branch=release/jswz_v2.14\ncommit=a84f91c2\nbuild_time=2026-12-17 09:10:05\n",
    "/home/servbin/jswz_s4/config/server_s4.json": JSON.stringify({
      serverId: 4,
      serverName: "决胜2 · 4区内网测试服",
      listenPort: 19004,
      mysql: {
        host: "192.168.1.243",
        port: 8306,
        cfgDb: "newsg_4cfg",
        gameDb: "newsg_4game",
      },
      redis: {
        mode: "cluster",
        nodes: ["192.168.1.243:7001", "192.168.1.243:7002", "192.168.1.243:7003"],
      },
      hotfix: {
        allowGmCommand: true,
        logLevel: "info",
      },
    }, null, 2),
    "/home/servbin/jswz_s4/config/redis_cluster.yml": "cluster:\n  enabled: true\n  timeout_ms: 2500\n  nodes:\n    - 192.168.1.243:7001\n    - 192.168.1.243:7002\n    - 192.168.1.243:7003\n",
    "/home/servbin/jswz_s4/config/open_plan_whitelist.json": JSON.stringify({
      openHeroes: [1007, 1019, 1031, 1044],
      openMounts: [2001, 2005],
      updatedBy: "ops",
    }, null, 2),
    "/home/servbin/jswz_s4/scripts/restart_s4.sh": "#!/usr/bin/env bash\nset -euo pipefail\ncd /home/servbin/jswz_s4\nsupervisorctl restart jswz_s4_game jswz_s4_battle\nsleep 2\nsupervisorctl status | grep jswz_s4\n",
    "/home/servbin/jswz_s4/scripts/hotfix_reload.sh": "#!/usr/bin/env bash\ncurl -sS -X POST http://127.0.0.1:19004/admin/reload-cfg\necho ''\n",
    "/home/servbin/jswz_s4/logs/game_s4.log": [
      "[2026-12-17 09:41:02.118] INFO  [world] loaded newsg_4cfg (312 tables) in 384ms",
      "[2026-12-17 09:41:15.402] INFO  [redis] cluster slots refreshed (3 masters, 16384 slots)",
      "[2026-12-17 09:42:08.910] INFO  [guild_war] round=4 matched guild 4001 vs 4008",
      "[2026-12-17 09:42:49.004] WARN  [cross_gate] slow packet uid=100842 rtt=142ms",
      "[2026-12-17 09:43:11.621] INFO  [hero_skill] hotfix v2.14.8 active",
    ].join("\n"),
    "/home/servbin/jswz_s4/logs/battle_error.log": "[2026-12-17 09:38:11] WARN [replay] frame 412 fallback seed=881920\n",
    "/home/servbin/jswz_s4/logs/pay_callback.log": "[2026-12-17 09:41:48] INFO order=202612170091 uid=100842 status=verified\n",
  };
  sshFileContents.set(connectionId, files);

  if (sshTransferQueue.length === 0) {
    sshTransferQueue.push(
      {
        transferId: `xfer-${transferSeq++}`,
        connectionId,
        remotePath: "/home/servbin/jswz_s4/logs/game_s4.log",
        localPath: "/Users/shelby/Downloads/sshDownLoad/game_s4.log",
        status: "running",
        transferredBytes: 5420100,
        totalBytes: 8429102,
        speedBytesPerSecond: 1482000,
        message: "正在分块拉取日志文件…",
        updatedAt: Date.now() - 2000,
      },
      {
        transferId: `xfer-${transferSeq++}`,
        connectionId,
        remotePath: "/home/servbin/dbback/newsg_4cfg_20261217_0900.sql.gz",
        localPath: "/Users/shelby/Downloads/sshDownLoad/newsg_4cfg_20261217_0900.sql.gz",
        status: "success",
        transferredBytes: 12489120,
        totalBytes: 12489120,
        speedBytesPerSecond: 6244560,
        message: "传输完成",
        updatedAt: Date.now() - 180000,
      },
    );
  }
}

export function getMockSshDefaultWhitelist() {
  return [...DEFAULT_WHITELIST];
}

export function buildMockSshInitialTerminal(connection) {
  const user = connection?.username || "root";
  const host = connection?.host || "192.168.1.243";
  const cwd = "/home/servbin/jswz_s4";
  return [
    { kind: "system", text: `Connected to ${user}@${host}:${connection?.port || 22} (OpenSSH_8.7 · ${String(connection?.sshCharset || "utf8").toUpperCase()})` },
    { kind: "muted", text: "Last login: Thu Dec 17 09:12:41 2026 from 192.168.1.88" },
    { kind: "prompt", text: `[${user}@jswz-prod-s4 ${cwd}]# supervisorctl status` },
    { kind: "ok", text: "jswz_s4_game                     RUNNING   pid 24918, uptime 3 days, 18:22:10" },
    { kind: "ok", text: "jswz_s4_battle                   RUNNING   pid 24921, uptime 3 days, 18:22:09" },
    { kind: "ok", text: "jswz_s4_gateway                  RUNNING   pid 24925, uptime 3 days, 18:22:09" },
    { kind: "prompt", text: `[${user}@jswz-prod-s4 ${cwd}]# tail -n 3 logs/game_s4.log` },
    { kind: "output", text: "[2026-12-17 09:42:08.910] INFO  [guild_war] round=4 matched guild 4001 vs 4008" },
    { kind: "warn", text: "[2026-12-17 09:42:49.004] WARN  [cross_gate] slow packet uid=100842 rtt=142ms" },
    { kind: "output", text: "[2026-12-17 09:43:11.621] INFO  [hero_skill] hotfix v2.14.8 active" },
  ];
}

export function listMockSshDirectory(connectionId, dirPath) {
  initSshSeed(connectionId);
  const dirs = sshFileTrees.get(connectionId) || {};
  const normalized = normalizeLinuxPath(dirPath) || "/";
  return clone(dirs[normalized] || []);
}

export function getMockSshCwd(sessionId) {
  return sshCwdBySession.get(sessionId) || "/home/servbin/jswz_s4";
}

export function setMockSshCwd(sessionId, dirPath) {
  const next = normalizeLinuxPath(dirPath) || "/home/servbin/jswz_s4";
  sshCwdBySession.set(sessionId, next);
  return next;
}

export function readMockSshFile(connectionId, filePath) {
  initSshSeed(connectionId);
  const files = sshFileContents.get(connectionId) || {};
  const content = files[filePath] ?? `# ${filePath}\n# (mock preview content)\n`;
  const lines = content.split("\n");
  const isLargeLog = filePath.endsWith("game_s4.log") && false;
  return {
    filePath,
    content,
    truncated: isLargeLog,
    totalLines: lines.length,
    previewLineLimit: 500,
  };
}

export function writeMockSshFile(connectionId, filePath, content) {
  initSshSeed(connectionId);
  const files = sshFileContents.get(connectionId) || {};
  files[filePath] = String(content ?? "");
  sshFileContents.set(connectionId, files);
}

export function createMockSshEntry(connectionId, parentPath, name, isDirectory) {
  initSshSeed(connectionId);
  const dirs = sshFileTrees.get(connectionId) || {};
  const cleanName = String(name || "").trim().replace(/^\/+|\/+$/g, "");
  if (!cleanName) throw new Error("名称不能为空");
  const normalizedParent = normalizeLinuxPath(parentPath) || "/";
  const fullPath = normalizedParent === "/" ? `/${cleanName}` : `${normalizedParent}/${cleanName}`;
  const list = dirs[normalizedParent] || [];
  if (list.some((item) => item.name === cleanName)) throw new Error("同名文件或目录已存在");
  list.unshift({
    name: cleanName,
    path: fullPath,
    isDirectory,
    size: isDirectory ? 0 : 0,
    mtime: "2026-12-17 09:45",
  });
  dirs[normalizedParent] = list;
  if (isDirectory) dirs[fullPath] ||= [];
  else {
    const files = sshFileContents.get(connectionId) || {};
    files[fullPath] = "";
    sshFileContents.set(connectionId, files);
  }
  return fullPath;
}

export function deleteMockSshEntry(connectionId, targetPath) {
  initSshSeed(connectionId);
  const dirs = sshFileTrees.get(connectionId) || {};
  const normalized = normalizeLinuxPath(targetPath);
  const idx = normalized.lastIndexOf("/");
  const parent = idx <= 0 ? "/" : normalized.slice(0, idx);
  if (dirs[parent]) {
    dirs[parent] = dirs[parent].filter((item) => item.path !== normalized);
  }
  delete dirs[normalized];
}

export function runMockSshCommand(connectionId, sessionId, commandLine, user = "root") {
  initSshSeed(connectionId);
  const trimmed = String(commandLine || "").trim();
  const cwd = getMockSshCwd(sessionId);
  const promptLine = { kind: "prompt", text: `[${user}@jswz-prod-s4 ${cwd}]# ${trimmed}` };
  if (!trimmed) return { lines: [promptLine], cwd, clear: false };
  if (trimmed === "clear") return { lines: [], cwd, clear: true };
  if (trimmed === "pwd") return { lines: [promptLine, { kind: "output", text: cwd }], cwd, clear: false };
  if (trimmed === "supervisorctl status") {
    return {
      lines: [
        promptLine,
        { kind: "ok", text: "jswz_s4_game                     RUNNING   pid 24918, uptime 3 days, 18:22:10" },
        { kind: "ok", text: "jswz_s4_battle                   RUNNING   pid 24921, uptime 3 days, 18:22:09" },
        { kind: "ok", text: "jswz_s4_gateway                  RUNNING   pid 24925, uptime 3 days, 18:22:09" },
      ],
      cwd,
      clear: false,
    };
  }
  if (trimmed === "ls" || trimmed === "ls -la" || trimmed === "ll") {
    const entries = listMockSshDirectory(connectionId, cwd);
    const out = entries.map((entry) => ({
      kind: entry.isDirectory ? "dir" : "output",
      text: `${entry.isDirectory ? "drwxr-xr-x" : "-rw-r--r--"}  ${String(entry.size).padStart(9, " ")}  ${entry.mtime}  ${entry.name}${entry.isDirectory ? "/" : ""}`,
    }));
    return { lines: [promptLine, ...(out.length ? out : [{ kind: "muted", text: "total 0" }])], cwd, clear: false };
  }
  if (trimmed.startsWith("cd ")) {
    const target = trimmed.slice(3).trim();
    let next = cwd;
    if (target === "..") {
      const idx = cwd.lastIndexOf("/");
      next = idx <= 0 ? "/" : cwd.slice(0, idx);
    } else if (target.startsWith("/")) {
      next = normalizeLinuxPath(target);
    } else {
      next = cwd === "/" ? `/${target}` : `${cwd}/${target}`;
    }
    const dirs = sshFileTrees.get(connectionId) || {};
    if (!dirs[next]) {
      return { lines: [promptLine, { kind: "error", text: `bash: cd: ${target}: No such file or directory` }], cwd, clear: false };
    }
    setMockSshCwd(sessionId, next);
    return { lines: [promptLine], cwd: next, clear: false };
  }
  if (trimmed.startsWith("cat ")) {
    const target = trimmed.slice(4).trim();
    const full = target.startsWith("/") ? normalizeLinuxPath(target) : (cwd === "/" ? `/${target}` : `${cwd}/${target}`);
    const files = sshFileContents.get(connectionId) || {};
    if (!(full in files)) {
      return { lines: [promptLine, { kind: "error", text: `cat: ${target}: No such file` }], cwd, clear: false };
    }
    return {
      lines: [promptLine, ...files[full].split("\n").map((line) => ({ kind: "output", text: line }))],
      cwd,
      clear: false,
    };
  }
  return {
    lines: [promptLine, { kind: "muted", text: `Executed '${trimmed}' (preview shell: try ls, pwd, cd logs, cat version.txt, supervisorctl status, clear)` }],
    cwd,
    clear: false,
  };
}

export function getMockSshExternalEditors() {
  return [
    { name: "Visual Studio Code", path: "/Applications/Visual Studio Code.app/Contents/MacOS/Electron" },
    { name: "Cursor", path: "/Applications/Cursor.app/Contents/MacOS/Cursor" },
    { name: "Sublime Text", path: "/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl" },
  ];
}

export function getMockSshTransfers(connectionId) {
  initSshSeed(connectionId);
  return clone(sshTransferQueue);
}

export function startMockSshDownload(connectionId, remotePath, { compressed = false, localDir = "/Users/shelby/Downloads/sshDownLoad" } = {}) {
  initSshSeed(connectionId);
  const fileName = remotePath.split("/").filter(Boolean).pop() || "archive";
  const finalName = compressed ? `${fileName}.tar.gz` : fileName;
  const task = {
    transferId: `xfer-${transferSeq++}`,
    connectionId,
    remotePath,
    localPath: `${localDir.replace(/\/+$/, "")}/${finalName}`,
    status: "running",
    transferredBytes: 1024 * 512,
    totalBytes: 4 * 1024 * 1024,
    speedBytesPerSecond: 2 * 1024 * 1024,
    message: compressed ? "正在远程打包并下载…" : "正在下载到本地…",
    updatedAt: Date.now(),
  };
  sshTransferQueue.unshift(task);
  return clone(task);
}

export function cancelMockSshTransfer(transferId) {
  const item = sshTransferQueue.find((task) => task.transferId === transferId);
  if (item && item.status === "running") {
    item.status = "canceled";
    item.message = "已由用户取消 (Ctrl+Z)";
    item.updatedAt = Date.now();
  }
  return clone(sshTransferQueue);
}

export function getMockSshMonitorSnapshot(connectionId) {
  const isOps = connectionId === "demo-ssh-ops";
  return {
    time: Date.now(),
    system: {
      os: "CentOS Stream 9",
      kernel: "5.14.0-427.16.1.el9_4.x86_64",
      arch: "x86_64",
      hostname: isOps ? "jswz-ops-relay" : "jswz-prod-s4",
    },
    cpu: {
      loadAvg: isOps ? "0.42 0.38 0.31" : "3.84 3.41 2.96",
      cores: 16,
    },
    memory: {
      totalMb: 65536,
      usedMb: isOps ? 18420 : 42188,
      freeMb: isOps ? 47116 : 23348,
      usedPercent: isOps ? 28.1 : 64.4,
    },
    networks: [
      { name: "eth0", rxBytes: 184920144020, txBytes: 249102884100 },
      { name: "eth1 (内网)", rxBytes: 91284012040, txBytes: 88410294120 },
      { name: "lo", rxBytes: 1420194810, txBytes: 1420194810 },
    ],
    disks: [
      { filesystem: "/dev/nvme0n1p2", mount: "/", total: "200G", used: "74.2G", free: "125.8G", usedPercent: "37%" },
      { filesystem: "/dev/nvme1n1p1", mount: "/home/servbin", total: "1.0T", used: "618G", free: "406G", usedPercent: "60%" },
      { filesystem: "/dev/sdb1", mount: "/home/servbin/dbback", total: "2.0T", used: "1.42T", free: "594G", usedPercent: "71%" },
    ],
    diskIo: [
      { name: "nvme0n1", readSectors: 1940281, writeSectors: 4820194 },
      { name: "nvme1n1", readSectors: 8841022, writeSectors: 14920140 },
    ],
    trace: {
      raw: [
        "traceroute to 192.168.1.243 (192.168.1.243), 30 hops max, 60 byte packets",
        " 1  gateway.lan (192.168.1.1)  0.412 ms  0.388 ms  0.361 ms",
        " 2  core-sw-02.idc (10.10.0.2)  0.914 ms  0.892 ms  0.875 ms",
        " 3  jswz-prod-s4 (192.168.1.243)  1.184 ms  1.142 ms  1.129 ms",
      ].join("\n"),
    },
  };
}

function normalizeLinuxPath(dirPath) {
  const trimmed = String(dirPath || "").trim().replace(/\/+/g, "/");
  if (!trimmed) return "";
  if (trimmed.length > 1 && trimmed.endsWith("/")) return trimmed.slice(0, -1);
  return trimmed.startsWith("/") ? trimmed : `/${trimmed}`;
}

const mockSshSessions = new Map();
const mockExternalTempFiles = new Map();

function formatPrompt(user, cwd) {
  return `\x1b[32m[${user || "root"}@jswz-prod-s4 \x1b[36m${cwd}\x1b[32m]#\x1b[0m `;
}

export function connectMockSshSession({ connectionId, sessionId, username = "root", host = "192.168.1.243", port = "22", sshCharset = "utf8" } = {}) {
  initSshSeed(connectionId);
  const cwd = getMockSshCwd(sessionId);
  mockSshSessions.set(sessionId, { connectionId, username, host, port, sshCharset, buffer: "" });
  const welcome = [
    `\x1b[90mConnected to ${username}@${host}:${port} (OpenSSH_8.7 · ${String(sshCharset).toUpperCase()})\x1b[0m`,
    `\x1b[90mLast login: Thu Dec 17 09:12:41 2026 from 192.168.1.88\x1b[0m`,
    `${formatPrompt(username, cwd)}supervisorctl status`,
    `\x1b[32mjswz_s4_game                     RUNNING   pid 24918, uptime 3 days, 18:22:10\x1b[0m`,
    `\x1b[32mjswz_s4_battle                   RUNNING   pid 24921, uptime 3 days, 18:22:09\x1b[0m`,
    `\x1b[32mjswz_s4_gateway                  RUNNING   pid 24925, uptime 3 days, 18:22:09\x1b[0m`,
    `${formatPrompt(username, cwd)}tail -n 3 logs/game_s4.log`,
    `[2026-12-17 09:42:08.910] INFO  [guild_war] round=4 matched guild 4001 vs 4008`,
    `\x1b[33m[2026-12-17 09:42:49.004] WARN  [cross_gate] slow packet uid=100842 rtt=142ms\x1b[0m`,
    `[2026-12-17 09:43:11.621] INFO  [hero_skill] hotfix v2.14.8 active`,
    formatPrompt(username, cwd),
  ].join("\r\n");
  return { sessionId, connected: true, cwd, charset: sshCharset, initialAnsi: welcome };
}

export function disconnectMockSshSession(sessionId) {
  mockSshSessions.delete(sessionId);
}

export function handleMockSshInput(sessionId, rawData = "") {
  const session = mockSshSessions.get(sessionId);
  if (!session) return "";
  let out = "";
  const str = String(rawData);
  for (let i = 0; i < str.length; i += 1) {
    const ch = str[i];
    if (ch === "\x03") {
      session.buffer = "";
      out += `^C\r\n${formatPrompt(session.username, getMockSshCwd(sessionId))}`;
    } else if (ch === "\x0c") {
      session.buffer = "";
      out += `\x1b[2J\x1b[H${formatPrompt(session.username, getMockSshCwd(sessionId))}`;
    } else if (ch === "\x7f" || ch === "\b") {
      if (session.buffer.length > 0) {
        session.buffer = session.buffer.slice(0, -1);
        out += "\b \b";
      }
    } else if (ch === "\r" || ch === "\n") {
      const cmdLine = session.buffer;
      session.buffer = "";
      const res = runMockSshCommand(session.connectionId, sessionId, cmdLine, session.username);
      if (res.clear) {
        out += `\x1b[2J\x1b[H${formatPrompt(session.username, res.cwd)}`;
      } else {
        const bodyLines = res.lines
          .slice(1)
          .map((line) => {
            if (line.kind === "error") return `\x1b[31m${line.text}\x1b[0m`;
            if (line.kind === "ok") return `\x1b[32m${line.text}\x1b[0m`;
            if (line.kind === "dir") return `\x1b[36m${line.text}\x1b[0m`;
            if (line.kind === "muted") return `\x1b[90m${line.text}\x1b[0m`;
            return line.text;
          });
        out += bodyLines.length
          ? `\r\n${bodyLines.join("\r\n")}\r\n${formatPrompt(session.username, res.cwd)}`
          : `\r\n${formatPrompt(session.username, res.cwd)}`;
      }
    } else if (ch >= " " || ch === "\t") {
      session.buffer += ch;
      out += ch;
    }
  }
  return out;
}

export function isMockDirDeleteAllowed(dirPath, whitelist = DEFAULT_WHITELIST) {
  const norm = normalizeLinuxPath(dirPath);
  if (!norm || norm === "/" || String(dirPath || "").includes("..")) return false;
  return (Array.isArray(whitelist) ? whitelist : DEFAULT_WHITELIST).some((root) => {
    const r = normalizeLinuxPath(root);
    return r && r !== "/" && norm !== r && norm.startsWith(`${r}/`);
  });
}

export function readMockSshFileContent(connectionId, filePath) {
  return readMockSshFile(connectionId, filePath).content;
}

export function openMockExternalEditor(connectionId, filePath) {
  const tempPath = `/tmp/blackcat-ssh-edit/mock-${Date.now()}-${filePath.split("/").pop() || "file.txt"}`;
  mockExternalTempFiles.set(tempPath, readMockSshFileContent(connectionId, filePath));
  return { tempPath };
}

export function readMockExternalEditFile(tempPath) {
  if (!mockExternalTempFiles.has(tempPath)) {
    throw new Error("外部编辑临时文件不存在或已被清理");
  }
  return mockExternalTempFiles.get(tempPath);
}

export function uploadMockSshFiles(connectionId, remoteDir, localPaths = []) {
  initSshSeed(connectionId);
  const dirs = sshFileTrees.get(connectionId) || {};
  const normDir = normalizeLinuxPath(remoteDir) || "/";
  const uploaded = [];
  for (const localPath of localPaths) {
    const fileName = String(localPath || "").split(/[\\/]/).filter(Boolean).pop() || "upload.txt";
    const remotePath = normDir === "/" ? `/${fileName}` : `${normDir}/${fileName}`;
    const list = dirs[normDir] || [];
    if (!list.some((item) => item.name === fileName)) {
      list.unshift({ name: fileName, path: remotePath, isDirectory: false, size: 4096, mtime: "2026-12-17 09:46" });
      dirs[normDir] = list;
    }
    const task = {
      transferId: `xfer-${transferSeq++}`,
      connectionId,
      remotePath,
      localPath: String(localPath),
      status: "success",
      transferredBytes: 4096,
      totalBytes: 4096,
      speedBytesPerSecond: 1024000,
      message: "上传完成",
      updatedAt: Date.now(),
    };
    sshTransferQueue.unshift(task);
    uploaded.push(clone(task));
  }
  return uploaded;
}
