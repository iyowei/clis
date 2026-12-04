// 副本集与账号初始化 (mongosh --nodb, 脚本自己用 root 凭据连接)
// 参数全部来自环境变量, 不经过 shell 拼接。幂等, 可重复执行。
// 支持主业务库 (MONGO_APP_*) 与可选附加业务库 (MONGO_EXTRA_APPS=db:user:pwd,...), 按库隔离 readWrite 权限。
// 多节点发生故障切主后重跑 make init 时, 会自动根据 hello().primary 路由至当前主节点完成建号或轮换口令。

const env = process.env;
const RESERVED_DBS = { admin: true, local: true, config: true };

const parseLocaleTag = (raw) => {
  if (!raw) return null;
  const v = String(raw).trim().toLowerCase();
  if (!v) return null;
  if (v === 'en' || v.startsWith('en-') || v.startsWith('en_')) return 'en';
  if (v === 'zh' || v.startsWith('zh-') || v.startsWith('zh_')) return 'zh';
  return null;
};

const LOCALE =
  parseLocaleTag(env.CODD_LANG) || parseLocaleTag(env.CODD_LOCALE) || 'zh';

const t = (zh, en) => (LOCALE === 'en' ? en : zh);

const fail = (msg) => {
  print(t(`错误: ${msg}`, `Error: ${msg}`));
  quit(1);
};

const need = (name) => {
  const v = env[name];
  if (!v) {
    fail(
      t(
        `缺少环境变量 ${name}`,
        `Missing required environment variable: ${name}`,
      ),
    );
  }
  return v;
};

const checkAlnum = (v, label) => {
  if (!/^[A-Za-z0-9]+$/.test(v) || v === 'CHANGE_ME') {
    fail(
      t(
        `${label} 只允许字母和数字, 且不能是模板值 CHANGE_ME`,
        `${label} must be alphanumeric and cannot be placeholder CHANGE_ME`,
      ),
    );
  }
  return v;
};

const alnum = (name) => checkAlnum(need(name), name);

const checkDbName = (v, label) => {
  if (!v || v.length > 63 || !/^[A-Za-z0-9_-]+$/.test(v)) {
    fail(
      t(
        `${label} 只允许字母, 数字, 下划线, 连字符, 且长度须为 1-63`,
        `${label} must be 1-63 chars containing only letters, digits, '_', or '-'`,
      ),
    );
  }
  if (RESERVED_DBS[v]) {
    fail(
      t(
        `${label} 不能使用保留系统库名 ${v}`,
        `${label} cannot use reserved system database name: ${v}`,
      ),
    );
  }
  return v;
};

const parseAppSpecs = () => {
  const primaryDb = checkDbName(
    need('MONGO_APP_DATABASE'),
    'MONGO_APP_DATABASE',
  );
  const primaryUser = alnum('MONGO_APP_USER');
  const primaryPwd = alnum('MONGO_APP_PASSWORD');
  const specs = [{ db: primaryDb, user: primaryUser, pwd: primaryPwd }];
  const seen = {};
  seen[primaryDb] = true;

  const extra = env.MONGO_EXTRA_APPS;
  if (!extra || !extra.trim()) return specs;

  let entryIdx = 0;
  for (const rawEntry of extra.split(',')) {
    const entry = rawEntry.trim();
    if (!entry) continue;
    entryIdx += 1;
    const parts = entry.split(':');
    if (parts.length !== 3) {
      fail(
        t(
          `MONGO_EXTRA_APPS 第 ${entryIdx} 项格式必须为 库名:用户名:密码 (且均不含冒号)`,
          `MONGO_EXTRA_APPS entry #${entryIdx} must use format db:user:password (no extra colons)`,
        ),
      );
    }
    const db = checkDbName(
      parts[0],
      t(
        `MONGO_EXTRA_APPS 第 ${entryIdx} 项库名`,
        `MONGO_EXTRA_APPS entry #${entryIdx} database`,
      ),
    );
    if (seen[db]) {
      fail(
        t(
          `MONGO_EXTRA_APPS 存在重复业务库名: ${db}`,
          `Duplicate database name in MONGO_EXTRA_APPS: ${db}`,
        ),
      );
    }
    seen[db] = true;
    const user = checkAlnum(
      parts[1],
      t(
        `MONGO_EXTRA_APPS 第 ${entryIdx} 项 (${db}) 用户名`,
        `MONGO_EXTRA_APPS entry #${entryIdx} (${db}) username`,
      ),
    );
    const pwd = checkAlnum(
      parts[2],
      t(
        `MONGO_EXTRA_APPS 第 ${entryIdx} 项 (${db}) 密码`,
        `MONGO_EXTRA_APPS entry #${entryIdx} (${db}) password`,
      ),
    );
    specs.push({ db, user, pwd });
  }
  return specs;
};

const parseRsRole = () => {
  const role = (env.RS_ROLE || 'primary').trim();
  if (role !== 'primary' && role !== 'secondary') {
    fail(
      t(
        `RS_ROLE 只允许 primary 或 secondary, 当前为 ${role}`,
        `RS_ROLE must be 'primary' or 'secondary', got ${role}`,
      ),
    );
  }
  return role;
};

const parseRsMembers = () => {
  const port = env.MONGO_PORT || '27117';
  const fallbackHost = env.RS_MEMBER_HOST || `mongo:${port}`;
  const raw = env.RS_MEMBERS;
  if (!raw || !raw.trim()) {
    return [{ _id: 0, host: fallbackHost }];
  }
  const members = [];
  const seen = {};
  for (const rawEntry of raw.split(',')) {
    const entry = rawEntry.trim();
    if (!entry) continue;
    const m = /^([A-Za-z0-9._-]+):(\d{1,5})$/.exec(entry);
    if (!m) {
      fail(
        t(
          `RS_MEMBERS 条目格式必须为 主机:端口, 当前为 ${entry}`,
          `RS_MEMBERS entry must use format host:port, got ${entry}`,
        ),
      );
    }
    const portNum = Number(m[2]);
    if (!Number.isInteger(portNum) || portNum < 1 || portNum > 65535) {
      fail(
        t(
          `RS_MEMBERS 端口超出范围 (1-65535): ${entry}`,
          `RS_MEMBERS port out of range (1-65535): ${entry}`,
        ),
      );
    }
    if (seen[entry]) {
      fail(
        t(
          `RS_MEMBERS 存在重复成员地址: ${entry}`,
          `Duplicate member address in RS_MEMBERS: ${entry}`,
        ),
      );
    }
    seen[entry] = true;
    members.push({ _id: members.length, host: entry });
  }
  if (members.length === 0) {
    return [{ _id: 0, host: fallbackHost }];
  }
  if (members.length > 1) {
    members[0].priority = 2;
    for (let i = 1; i < members.length; i += 1) {
      members[i].priority = 1;
    }
  }
  return members;
};

const host = env.MONGO_HOST || 'mongo';
const port = env.MONGO_PORT || '27117';
const rootUser = alnum('MONGO_INITDB_ROOT_USERNAME');
const rootPwd = alnum('MONGO_INITDB_ROOT_PASSWORD');
const appSpecs = parseAppSpecs();
const backupUser = alnum('MONGO_BACKUP_USER');
const backupPwd = alnum('MONGO_BACKUP_PASSWORD');
const rsName = env.RS_NAME || 'rs0';
const rsRole = parseRsRole();
const rsMembers = parseRsMembers();

if (rsRole === 'secondary') {
  print(
    t(
      '从节点模式 (RS_ROLE=secondary): 跳过本机初始化与建号, 等待主引导节点执行 init 并自动同步',
      'Secondary mode (RS_ROLE=secondary): skipping local init and user setup; waiting for primary bootstrap and sync',
    ),
  );
  quit(0);
}

const directUri = (targetHostPort) =>
  `mongodb://${rootUser}:${rootPwd}@${targetHostPort}/admin` +
  '?authSource=admin&directConnection=true' +
  '&serverSelectionTimeoutMS=120000&connectTimeoutMS=120000';

let conn = new Mongo(directUri(`${host}:${port}`));
let admin = conn.getDB('admin');

print(t('步骤 1/4: 检查副本集状态', 'Step 1/4: Checking replica set status'));
let needInit = false;
try {
  admin.adminCommand({ replSetGetStatus: 1 });
  print(t('副本集已初始化, 跳过', 'Replica set already initialized; skipping'));
} catch (e) {
  if (e.codeName === 'NotYetInitialized') {
    needInit = true;
  } else {
    throw e;
  }
}

if (needInit) {
  if (rsMembers.length > 1) {
    print(
      t(
        '等待多节点副本集其余成员就绪 (最多 60 秒)...',
        'Waiting for peer replica set members to become reachable (up to 60s)...',
      ),
    );
    const selfHostPort = `${host}:${port}`;
    const peers = rsMembers
      .map((m) => m.host)
      .filter((h) => h !== selfHostPort);
    for (let waitSec = 0; waitSec < 60; waitSec += 2) {
      let allReachable = true;
      for (const peer of peers) {
        try {
          new Mongo(
            `mongodb://${peer}/admin?directConnection=true&serverSelectionTimeoutMS=1500&connectTimeoutMS=1500`,
          )
            .getDB('admin')
            .adminCommand({ ping: 1 });
        } catch (e) {
          const errName = e && e.name ? String(e.name) : '';
          const msg = e && e.message ? String(e.message) : String(e);
          if (
            errName === 'MongoNetworkError' ||
            errName === 'MongoNetworkTimeoutError' ||
            errName === 'MongoServerSelectionError' ||
            msg.includes('ECONNREFUSED') ||
            msg.includes('ETIMEDOUT') ||
            msg.includes('ENOTFOUND') ||
            msg.includes('EAI_AGAIN') ||
            msg.includes('Server selection timed out') ||
            msg.includes('socket')
          ) {
            allReachable = false;
            break;
          }
        }
      }
      if (allReachable) {
        print(
          t(
            '全部副本集成员网络与端口已就绪',
            'All replica set members are reachable',
          ),
        );
        break;
      }
      sleep(2000);
    }
  }
  // 显式声明成员地址。多节点场景将首个成员设 priority=2 为默认主节点
  const memberHosts = rsMembers.map((m) => m.host).join(', ');
  print(
    t(
      `初始化副本集 ${rsName}, 成员: ${memberHosts}`,
      `Initiating replica set ${rsName}, members: ${memberHosts}`,
    ),
  );
  printjson(
    admin.adminCommand({
      replSetInitiate: {
        _id: rsName,
        members: rsMembers,
      },
    }),
  );
}

print(t('步骤 2/4: 等待主节点就绪', 'Step 2/4: Waiting for writable primary'));
let ready = false;
for (let i = 0; i < 90; i += 1) {
  try {
    const h = admin.hello();
    if (h.isWritablePrimary) {
      ready = true;
      break;
    }
    if (h.primary) {
      print(
        t(
          `检测到活跃主节点为 ${h.primary}, 自动路由并校验可写权限`,
          `Detected active primary ${h.primary}; routing and verifying writable state`,
        ),
      );
      conn = new Mongo(directUri(h.primary));
      admin = conn.getDB('admin');
      if (admin.hello().isWritablePrimary) {
        ready = true;
        break;
      }
    }
  } catch (e) {
    // 选举期间的瞬时错误, 继续等
  }
  sleep(1000);
}
if (!ready) {
  fail(
    t('90 秒内未选出主节点', 'No writable primary elected within 90 seconds'),
  );
}
print(t('主节点就绪', 'Primary is ready'));

function upsertUser(dbName, user, pwd, roles) {
  const target = conn.getDB(dbName);
  if (target.getUser(user)) {
    target.updateUser(user, { pwd, roles });
    print(
      t(
        `用户 ${user}@${dbName} 已存在, 已更新密码和角色`,
        `User ${user}@${dbName} exists; updated password and roles`,
      ),
    );
  } else {
    target.createUser({ user, pwd, roles });
    print(t(`用户 ${user}@${dbName} 已创建`, `Created user ${user}@${dbName}`));
  }
}

print(
  t(
    `步骤 3/4: 业务账号 (共 ${appSpecs.length} 个隔离业务库)`,
    `Step 3/4: Application users (${appSpecs.length} isolated ${appSpecs.length === 1 ? 'database' : 'databases'})`,
  ),
);
for (const spec of appSpecs) {
  upsertUser(spec.db, spec.user, spec.pwd, [
    { role: 'readWrite', db: spec.db },
  ]);
}

print(
  t(
    '步骤 4/4: 备份账号 (仅内置 backup 角色)',
    'Step 4/4: Backup user (built-in backup role only)',
  ),
);
upsertUser('admin', backupUser, backupPwd, [{ role: 'backup', db: 'admin' }]);

print(
  t(
    '副本集与账号初始化完成',
    'Replica set and account initialization complete',
  ),
);
