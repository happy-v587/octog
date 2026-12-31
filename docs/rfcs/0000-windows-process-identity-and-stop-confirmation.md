---
title: "RFC 0000 草案：Windows 进程身份与进程树停止确认"
description: "用产品之外的 Windows 原型，分别度量 supervisor 重启后的进程身份与整棵进程树的停止确认，只记录候选机制在各场景下的实际行为。"
---

简体中文 | [English](0000-windows-process-identity-and-stop-confirmation.en.md)

- Proposal Name: `windows_process_identity`
- Start Date: 2026-12-31
- RFC PR: [octog/octog#0000](https://github.com/octog/octog/pull/0000)
- Tracking Issue: [octog/octog#67](https://github.com/octog/octog/issues/67)

# 摘要与动机

octog 在 Windows 上尚无一处能确认一个存活 worker 已停止：AGENTS.md 记录“Windows confirmed stop of a live worker has no process start-time source”。产品目前用 `taskkill /PID <pid> /T /F` 回收进程树，它按父子关系遍历；规格 §5.2 已指出根进程先退出时树会断开。另一个问题藏在同一条路径里：supervisor 重启后读到的记录只有一个数字 PID，而 Windows 会复用 PID。把这两个问题分开，才能分别判断每种机制究竟证明了什么。

本草案不提出任何生产改动。它定义两个可以独立验收的子句，给出各自的判定规则，并用一个产品之外的原型逐个场景记录候选机制的实际行为。Issue #67 的合同把以下事项明确排除在外：不改 `taskkill` 语义，不引入 `process-wrap`、`windows` 或 `windows-sys`，不修订 invariant 8，不改 phase 值和依赖允许表。原型记录的行为不能证明任何候选机制可以进入生产，也不能证明应当修改 invariant 8。

# 两个子句

**子句一，进程身份（防 PID 复用）。** supervisor 重启后，记录里的 PID 是否仍是当初启动的那个进程。判定规则：

- proven：启动时记录 PID 和一个不属于 PID 的身份源；重启后重新读取身份源，两者一致。
- unknown：进程打不开、身份源读不到，或者没有可比较的记录。
- 原型另外记录一个可观测状态 mismatch：PID 仍能打开，但身份源与记录不一致，即这个数字现在属于另一个进程。合同只定义了 proven 和 unknown 两种标签；mismatch 是原型观察到的第三种状态，映射为哪一种留待人工决定（见“未决问题”）。

**子句二，进程树停止确认。** worker 及其全部后代是否都已退出。判定规则：

- proven：枚举完整，且枚举中的每个进程都已确认退出。
- unknown：出现 breakaway、根进程先于枚举退出、Job 创建或关联失败、结束失败，或者宽限期到期仍有进程存活。原型为每种原因保留独立的 reason，不合并。

两个子句彼此独立：子句一回答“记录里的进程是哪一个”，子句二回答“这些进程是否都已退出”。一个 Job Object 只回答第二个问题（见下文）。

# 候选机制

子句一的身份源，每个都单独度量：

| 身份源 | 启动时记录 | 重启后读取 | 说明 |
| --- | --- | --- | --- |
| 进程创建时间 | `GetProcessTimes` 的创建时间 | `OpenProcess(pid)` 后再读一次并比较 | 不需要 supervisor 持有任何句柄；依赖 PID 在两次读取之间没有被复用，复用后读到的是另一个进程的创建时间，比较结果为 mismatch |
| worker 创建的命名对象 | 对象名 | `OpenEventW` | 只能证明“某个进程仍持有这个对象”，不能把 PID 和进程绑定；worker 退出后对象消失，除非另一个进程复制了句柄 |
| supervisor 持有的进程句柄 | 句柄本身 | 无（重启后句柄不存在） | 句柄在 supervisor 存活期间始终指向同一个进程对象，是三者中唯一不依赖 PID 的；但重启后没有句柄，只能记为 unknown(no-record) |

子句二的停止机制，每个都单独度量：

| 机制 | 动作 | 枚举来源 | 已知边界 |
| --- | --- | --- | --- |
| Job Object 加 `KILL_ON_JOB_CLOSE` | `TerminateJobObject`，或关闭最后一个句柄 | `QueryInformationJobObject(JobObjectBasicProcessIdList)` | 以 `CREATE_BREAKAWAY_FROM_JOB` 创建的子进程不在 Job 内；Job 只在创建它的进程仍持有句柄时存在 |
| 按父子关系枚举后逐个结束 | 进程表快照，从根 PID 出发按父 PID 求闭包，再对每个 PID `OpenProcess` 后 `TerminateProcess` | 进程表快照 | 快照是一个时间点，之后派生的进程不在其中；PID 复用会把无关进程并入闭包 |
| 现有的 `taskkill /T /F` | 启动 `taskkill.exe /PID <pid> /T /F` | 由 `taskkill` 自己遍历 | 根进程已退出时 `taskkill` 找不到 PID，不会处理孤儿后代 |

原型另有一个 `request-only` 控制：它不发出任何结束动作，只用来确定性地触发宽限期到期和取消。它不是候选机制。

# Job Object 解决什么，不解决什么

Job Object 解决的是子句二。Job 成员列表是一份与父子关系无关的完整枚举：worker 退出后，它的后代仍在列表里，所以“根进程先死”不再让树失去可达性。`KILL_ON_JOB_CLOSE` 把“supervisor 意外消失”变成内核动作：最后一个句柄关闭时，Job 内的全部进程被结束。

Job Object 不解决子句一。supervisor 重启后，它能拿到的仍然只是记录里的 PID；Job 对象本身在创建它的进程消失、且没有其他句柄持有者时已经不存在，`OpenJobObject` 失败。原型用两个场景度量这一点：没有第二个持有者时，Job 随 supervisor 一起消失；有另一个进程持有句柄时，Job 存活，重启后的 supervisor 可以按名字打开并结束它。后一种情况需要有一个进程在 supervisor 之外持续存活，这与“supervisor 重启”的前提相冲突，原型只记录行为，不提出方案。

典型漂移例子：由“Job Object 能证明整棵树已停止”推出“它也解决了重启后的身份问题”。原型把这两件事放在不同的 RESULT 行里。

# 与 Phase 23 崩溃对账的对应

[RFC 0006 §2.4](0006-phase23-declarative-agent-orchestration.md) 规定：worker 崩溃后若进程仍存活或停止状态不可确认，保留锁、票据、worktree 与派发记录，Operation 保持 `Unknown`，不重新派发；父 Task 取消的完成条件是旧 worker 进程树已确认停止。

两个子句直接落在这条语义上，默认做法是不新增状态：

| 子句一 | 子句二 | 对应的现有处理 |
| --- | --- | --- |
| proven | proven | 旧 Attempt 已终态且进程树已确认停止，可以走现有人工确认后的新派发路径 |
| proven | unknown | 进程仍是当初那个但树未确认停止：保留锁、票据、worktree 与派发记录，Operation 保持 `Unknown` |
| unknown | proven | 记录不再能指向一个进程（已退出、PID 已复用或没有可比较的记录）：子句二若已证明树中每个进程退出，则停止这一事实成立；身份本身仍按 unknown 记录，不升级为 proven |
| unknown | unknown | 全部保留，Operation 保持 `Unknown` |

原型没有释放锁、票据、worktree 或派发记录的权限，也不改动任何状态机。上表只是把两种结果映射到既有规则，没有新增状态、事件或配置。

# 原型

原型位于 `prototypes/windows-process-identity/`，用 Rust 写成，没有依赖，自带 `Cargo.toml`（含空的 `[workspace]` 表）。它不放在产品 crate 里，也不放在根目录 `tests/` 下：`tests/` 下的测试目标属于根产品包 octog，而原型需要调用 `CreateJobObjectW`、`AssignProcessToJobObject`、`QueryInformationJobObject`、`CreateToolhelp32Snapshot`、`GetProcessTimes` 等产品不暴露的 Win32 接口，只能通过手写的 `unsafe extern "system"` 声明完成。产品 crate 声明 `#![forbid(unsafe_code)]`，invariant 8 也写着“this repository forbids unsafe”。把原型放在产品和 workspace 之外，主线、依赖允许表、phase 值与根 `Cargo.lock` 都不受影响。原型不引入 `windows-sys` 或任何其他 crate。invariant 8 的原文是“this repository forbids unsafe”，与合同对产品 crate 的读法有冲突；负责人在 octog/octog#67 的补充决定（评论 8248475018）中授权在这个开发专用目录内使用最小的手写 Win32 `unsafe` 声明，产品 crate、`#![forbid(unsafe_code)]`、invariant 8 和依赖允许表保持不变。

原型二进制以子命令方式运行自己的各个角色：`worker`、`child`、`grandchild`、深层树的 `node`、持有 Job 句柄的 `job-holder`、不做清理直接退出的 `crash-subject`，以及只凭记录文件启动的 `resume`。角色之间通过一个场景目录中的文件通信，环境变量清空，每个角色最多存活六十秒。supervisor 只结束自己从 ready 文件或父链枚举中记录过的 PID，并且先打开句柄再结束，不按名称结束任何进程。

每个场景输出三类行：`RESULT`（矩阵行、场景、子句、结果、原因）、`NOTE`（测量值）和 `ASSERT`（逐条 PASS 或 FAIL）。结果只使用 PASS / FAIL / BLOCKED / NOT_RUN。

红色基线（A-07）由 `red --mutant` 完成：把原型复制到一次性目录，只改一条语句，构建副本并运行一个场景，要求指定断言失败；再用未修改的二进制运行同一场景，要求通过；最后删除副本。断言不变，失败来自行为而不是编译或导入错误。两个变体是 `pid-only-identity`（身份比较恒为一致）和 `assume-stopped`（不观察存活就直接判定已停止）。

原型不能证明：任何候选机制可以进入生产；invariant 8、依赖允许表或 phase 值应当修改；在未运行过的 Windows 版本上的行为。

# 场景与验收矩阵对照

`cargo run --locked --quiet -- run` 运行全部场景；`run --scenario <name>` 运行指定场景。

| 矩阵行 | 场景 | 子句 | 可观察断言 |
| --- | --- | --- | --- |
| A-01 | `a01-tree-stop`：worker 派生子进程，子进程派生孙进程，分别用 Job、枚举、`taskkill` 停止 | 一、二 | `identity.handle-proven`、`identity.creation-time-proven`、`identity.named-object-held`；`stop.proven`、`stop.confirmed-three`、`stop.no-survivor` |
| A-02 | `a02-child-exits-first`（三种机制）；`a02-exited-handle-open`（Job、枚举）；`a02-grace-boundary-exited`、`a02-grace-boundary-alive`、`a02-grace-before-boundary-real`、`a02-grace-past-boundary-real` | 一、二 | `child.exited-before-stop`、`worker.exited-with-handle-open`、`identity.handle-proven`、`stop.not-proven`；边界：`stop.defined-at-boundary`、`stop.grace-expired-at-boundary`、`stop.proven-before-boundary`、`stop.grace-expired-past-boundary`；每个场景 `stop.claim-matches-survivors` |
| A-03 | `a03-no-child`、`a03-no-handle`、`a03-grace-unset`、`a03-grace-zero` | 一、二 | `tree.has-no-child`、`handle.closed`、`identity.handle-has-no-record`、`identity.creation-time-proven-without-handle`、`stop.defined`、`stop.reclaim-leaves-nothing` |
| A-04 | `a04-breakaway-denied`、`a04-breakaway-allowed`、`a04-job-create-failed`、`a04-job-assign-failed`、`a04-kill-failed`、`a04-reasons-distinct` | 二 | `breakaway.denied-by-job`、`breakaway.escaped-job`、`stop.unknown-when-descendant-escaped`、`job.failed`、`stop.failure-reports-tree-as-running`、`stop.terminate-failed`、`errors.four-distinct`；每个场景 `stop.reclaim-leaves-nothing` |
| A-05 | 仓库侧检查 | — | `git status --porcelain=v2` 与架构门禁 |
| A-07 | `a07-pid-reuse`，以及 `red --mutant pid-only-identity`、`red --mutant assume-stopped` | 一、二 | `identity.creation-time-not-proven-on-pid-reuse`、`identity.resumed-not-proven-on-pid-reuse`；红色：`red.injected-run-fails-on-assertion`、`red.restored-run-passes`、`red.copy-deleted` |
| A-09 | `a09-restart-identity`、`a09-crash-no-holder`、`a09-crash-with-holder`、`a09-handle-close`、`a09-cancel-during-stop`、`a09-grace-expiry` | 一、二 | `identity.resumed-creation-time-proven`、`identity.resumed-handle-has-no-record`、`subject.crashed`、`stop.kill-on-job-close-fires-on-crash`、`stop.resumed-cannot-open-job`、`worker.alive-while-holder-keeps-job-open`、`stop.resumed-controls-original-job`、`stop.kill-on-job-close-fires-on-close`、`stop.cancelled-without-claim`、`stop.grace-expired` |
| A-10 | `a10-deep-tree`：深度 3、每层 3 个分支，共 40 个进程，三种机制 | 二 | `tree.has-40-processes`、`stop.proven`、`stop.within-upper-bound`（30 秒） |

宽限期边界场景的约定：一次观测里先看存活状态，再看期限；期限恰好在当次观测到期时，已全部退出的树记为 proven，仍有存活进程的树记为 unknown(grace-expired)。`a02-grace-boundary-exited` 使用固定在边界上的时钟，结果取决于 `TerminateJobObject` 返回时进程是否已经退出，原型记录实际观察到的是哪一种。

# 实测结果

以下各行均为 NOT_RUN，原因相同：等待推送授权后由 PR 的 Windows 作业运行。作业运行后，本表按证据文件逐行填写，未执行或只看退出码的行不得记 PASS。

| 矩阵行 | 状态 | 原因 |
| --- | --- | --- |
| A-01 | NOT_RUN | 等待推送授权后由 PR 的 Windows 作业运行 |
| A-02 | NOT_RUN | 等待推送授权后由 PR 的 Windows 作业运行 |
| A-03 | NOT_RUN | 等待推送授权后由 PR 的 Windows 作业运行 |
| A-04 | NOT_RUN | 等待推送授权后由 PR 的 Windows 作业运行 |
| A-05 | NOT_RUN | 交付提交后在本地（macOS）运行仓库侧检查，结果记入 PR 正文 |
| A-06 | N/A | 没有新增配置项 |
| A-07 | NOT_RUN | 等待推送授权后由 PR 的 Windows 作业运行 |
| A-08 | NOT_RUN | 交付提交后在本地（macOS）核对 manifest、锁文件、工具链与 workspace，结果记入 PR 正文 |
| A-09 | NOT_RUN | 等待推送授权后由 PR 的 Windows 作业运行 |
| A-10 | NOT_RUN | 等待推送授权后由 PR 的 Windows 作业运行 |
| A-11 | N/A | 没有写入路径 |
| A-12 | N/A | 没有触及授权面 |
| 非 Windows 平台 | N/A | 原型只调用 Win32 接口；在 macOS 与 Linux 上二进制打印 `NOT_RUN` 后退出 |

# Windows 运行作业

合同授权在 `.github/workflows` 下新增一个 Windows 作业。作业 `windows-process-identity` 追加在现有 `ci.yml` 末尾，`runs-on: windows-latest`，在 `pull_request` 上自动运行，不依赖手动触发。它沿用现有作业的检出、固定工具链和缓存写法，步骤依次为：检出；确认原型目录存在（缺失即失败）；安装 1.95.0 与 rustfmt、clippy；恢复缓存；在原型目录运行 `cargo fmt --check` 和 `cargo clippy --locked --all-targets -- -D warnings`；运行 `cargo run --locked --quiet -- run --evidence evidence-run.txt`；运行两条 `red --mutant`；把证据文件打印到日志并上传为名为 `windows-process-identity-evidence` 的构建产物。它不修改任何现有作业。

`.github/workflows/AGENTS.md` 规定 CI 只自动化 AGENTS.md 已登记的命令，而 v1 合同禁止修改 AGENTS.md。负责人在同一补充决定中授权在根 `AGENTS.md` 的验收命令部分增加一条登记，写明原型的命令和 `windows-process-identity` 作业，做法与 #66 登记 `real-binary-e2e` 相同；除这一条登记外 AGENTS.md 不变，`.github/workflows/AGENTS.md` 无需同步修改。

运行环境是 GitHub 托管的 Windows runner（Windows Server），不是 Windows 11。合同的 Environment 字段写的是 Windows 11 和 PowerShell；本草案没有一行证据依赖 Windows 11，原型也不通过 PowerShell 脚本调用 Win32 接口。若日后有场景需要 Windows 11，该行须单独写明。

# Drawbacks

- 原型含有 `unsafe`，与“仓库禁止 unsafe”的表述冲突。负责人已授权它位于产品 crate 之外，但 invariant 8 的原文没有改，读者需要同时看 AGENTS.md 的登记才能知道这一处例外。
- 新增一个 Windows CI 作业，每次 PR 都会构建并运行原型，占用 runner 时间。
- 结果只在运行过它的 Windows 版本上成立；托管 runner 的版本随 GitHub 更新，不同时间的运行可能落在不同的 Windows Server 版本上。
- 红色基线验证的是原型自己的断言能被破坏，不是产品代码的任何行为。

# Rationale and alternatives

- **把原型放在根目录 `tests/` 下**：这些测试目标属于根产品包 octog，会让 `unsafe` 和 Win32 声明进入产品包，并要求改动根 manifest。没有采用。
- **引入 `windows-sys` 之类的 crate**：可以省去手写声明，但任何新依赖都要求同步修改 phase 值、允许表和规格，合同明确排除。原型没有依赖。
- **把 Job Object 当作身份来源**：Job 句柄只在创建它的进程存活时可用，重启后没有句柄，因此不能作为子句一的证据。原型把它放在子句二。
- **在运行时注入之外再做源码注入**：`red` 直接改一条语句，而不是通过运行期开关。这样副本与真实代码只差一处，断言面对的是被改过的行为本身。
- **不做这件事的影响**：Windows 上的停止确认继续只有 `taskkill` 一条路径，根进程先死时的孤儿后代仍不可达，身份问题继续没有可比较的记录。

# Prior art

- 规格 §5.2 已记录 Job Object 与 `taskkill` 的取舍，并写明 `taskkill` 无法覆盖根进程先死的情形。
- RFC 0127 的 Unix 原型用进程组确认停止，并把“信号发送成功不能证明停止”作为验收前提；本草案沿用同一原则，只把确认对象换成 Windows 的进程与 Job。
- RFC 0006 §2.4 的崩溃恢复语义是本草案映射两个子句的依据。

# Unresolved questions

- 原型中的 `unsafe` 是否允许，以及 CI 规矩与“禁止修改 AGENTS.md”的冲突如何处理：这两项已由 octog/octog#67 的补充决定（评论 8248475018）答复，见“原型”与“Windows 运行作业”两节。
- **mismatch 如何映射。** 它是“记录已失效”的确定证据，而不是“无法判断”。把它并入 unknown 还是单列，需要结合 Phase 23 的对账语义决定。
- **是否另开后续改动来修订 invariant 8 与依赖允许表。** 本草案不回答。
- **有第二个句柄持有者时 Job 可以在 supervisor 重启后被重新打开。** 这是否是一个可接受的部署形态，本草案不回答。

# Future possibilities

- 既然产品 crate 之外的 `unsafe` 原型已获授权进入仓库，Windows 上的停止确认可以按本草案的实测结果另开 RFC；是否推进由维护者决定。
- 若 Job Object 进入生产，需要同时定义 Job 的命名、持有与重启后的处置，以及它与 Phase 23 崩溃对账的衔接。
- 子句一的身份源若要在生产中使用，记录格式需要包含创建时间，并在 supervisor 重启后强制比较。
