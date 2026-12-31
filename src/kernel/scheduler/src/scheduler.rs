/*
NodeScheduler — 纯函数式、平台无关的服务调度器
=================================================

## 设计理念

这是一个平台无关的调度器，基于一个确定性的系统状态（来自 system_config KV 存储），
执行一次调度，得到一组 SchedulerAction，然后等待执行后（系统状态发生改变），
再进入下一次调度。调度本身是幂等的，但会依赖"上一次调度快照"来判断变更。

构建的是 **纯函数式（Pure Functional）** 的调度器核心：
- 确定性（Determinism）：给定 Input (Snapshot)，必然得到 Output (Actions)。排查 Bug 只需要 Input 数据。
- 极高的测试覆盖率：不需要 Mock 网络或外部存储，只需要构造内存 Struct。
- 开发解耦：调度器只关心逻辑（本文件），执行器只关心"如何把动作落地"（system_config_agent.rs / service.rs）。

## 核心实体（已实现）

- `ServiceSpec`  — 被调度对象，描述一个服务的目标状态和资源需求
    - `ServiceSpecType`: Kernel（内核服务, owner=root）| Service（系统服务）| App（用户应用, 有 owner_user_id）
    - `ServiceSpecState`: New → Deployed | DeployFailed | Abnormal | Disable | Deleted
- `NodeItem`      — 资源载体，描述一个物理/逻辑节点的能力和状态
    - `NodeType`: OOD | Server | Desktop | Mobile | Sensor | IoTController
    - `NodeState`: New → Prepare → Ready → Abnormal | Unavailable | Removing → Deleted
    - 包含 CPU/Memory/GPU 资源、labels（用于亲和性匹配）、network_zone
- `UserItem`      — 用户信息（userid, user_type: Root/Admin/User/Limited, 系统用户组 groups, 可选 res_pool_id）
- `ReplicaInstance` — ServiceSpec 在某个 Node 上的运行实例
    - `InstanceState`: Prepare | Running | Suspended | Deleted
    - 包含 last_update_time 用于存活检测（INSTANCE_ALIVE_TIME = 90s）
- `ServiceInfo`   — 调度器基于存活的 Instance 计算出的服务访问信息
    - SingleInstance（单实例）| RandomCluster（多实例集群，带权重）
- `OPTask`        — 运维任务定义（将在未来版本中被 Function Instance 取代，
    详见 design/arch/使用function_instance实现分布式调度器.md）
- `SchedulerAction` — 调度器输出的动作枚举

## Schedule Loop（已实现，见 system_config_agent.rs::schedule_loop）

正常每轮间隔 5 秒，失败后退避重试：
1. 从 system_config 拉取全量系统状态（dump_configs_for_scheduler）
2. 通过 create_scheduler_by_system_config() 构造 NodeScheduler 实例
3. 从 system_config 加载上一次调度快照（system/scheduler/snapshot）
4. 调用 scheduler.schedule(last_snapshot) 得到 Vec<SchedulerAction>
5. 通过 schedule_action_to_tx_actions() 将 SchedulerAction 转换为 KV 事务操作
6. 附加处理：更新 RBAC 策略、更新 Node 的 gateway_config（路由规则）
7. 快照有变化时，将 system/scheduler/snapshot 和调度动作一起通过 exec_tx() 提交

支持两种运行模式：
- Boot 模式（--boot）：仅执行一次调度，用于系统初始化
- Loop 模式：持续循环调度

## schedule() 四阶段流程（已实现）

Step1. resort_nodes() — 节点状态审查
    - New 节点 → Prepare（等待外部初始化完成后标记为 Ready）
    - Removing 节点 → Deleted
    - 小系统优化（节点数 ≤ 7）：如果 Step1 产生了动作，跳过 Step2，降低复杂度

Step2. schedule_spec_change() — ServiceSpec 实例化/反实例化（仅在 spec 发生变化时触发）
    - New → 过滤+打分选择最优节点，创建 ReplicaInstance，标记为 Deployed
    - Disable → 保留 node config item，仅把实例 target_state 收敛到 Stopped
    - Deleted → 对 App 保留 node config item，并把实例收敛到 `Stopped/Deleted`
    - 节点过滤（filter_node_for_instance）：检查节点状态(Ready)、类型(OOD/Server)、
      容器支持、CPU/Memory/GPU 资源、node_affinity 标签匹配
    - 节点打分（score_node）：资源充足度 + 负载均衡 + 网络亲和性

Step3. （TODO）优化 instance 的资源使用

Step4. calc_service_infos() — 基于存活的 Instance 计算 ServiceInfo
    - 只有 Running 状态且 last_update_time 在 INSTANCE_ALIVE_TIME 内的 Instance 才计入
    - 启动期调度器会注入 bootstrap 假上报（创建 Instance 时设置当前时间戳），
      避免内核服务之间的启动依赖环
    - fake service_info 也算一次成功刷新；同一 spec 两次刷新至少间隔 30 秒，
      但从没有可用实例变为有可用实例时立即刷新
    - 仅在 ServiceInfo 发生变化时才产生 UpdateServiceInfo Action

## 执行器层（system_config_agent.rs + service.rs，非本文件）

SchedulerAction 的执行由外部模块负责：
- ChangeNodeStatus     → 更新 nodes/{node_id}/config 中的 state
- ChangeServiceStatus  → 更新 services/{spec_id}/spec 或 users/.../apps/.../spec 中的 state
- InstanceReplica      → 写入 nodes/{node_id}/config 中的 kernel 或 app 配置
- RemoveInstance       → 对 App 保留 node config item，并把实例状态收敛到 `Stopped/Deleted`
- UpdateServiceInfo    → 更新 services/{spec_id}/info，供其他服务发现使用
- UpdateInstance       → （TODO: unimplemented for service type）

附加处理（在 schedule_loop 中执行）：
- 更新 RBAC 策略：根据 users/nodes/specs 的变化重新生成 system/rbac/policy
- 更新 Gateway 路由：根据 ServiceInfo 生成各 Node 的 gateway_config（process chain 规则）
    - Kernel/Service 服务 → 匹配 /kapi/{service_name} 路径
    - App 服务 → 匹配 host 前缀（子域名），支持 shortcut 快捷方式
    - 单实例本机 → 直接 forward 到 tcp:///127.0.0.1:{port}
    - 其他情况 → 通过 buckyos-select 路由

## 工作原则

- 最小改动原则：尽量不改动已有的 Instance（可以增加，少删除或修改）
- 对系统做控制的方法：
    - 绝对不要直接修改 Instance 和 ServiceInfo，这些由调度器管理
    - 修改 ServiceSpec：调整服务的"目标状态"
    - 修改 Node：调整节点的"目标状态"

## 尚未实现的规划功能（仅供参考，不代表当前能力）

以下功能在早期设计文档中提及，但尚未在代码中实现：
- 系统级管理（重启/暂停/启动/关闭/备份/恢复）
- 完整的用户管理（删除/停用/启用用户及其服务）
- Node 日常体检、维护（排空/暂停）、替换、区域维护
- Instance 动态资源调整、优先级管理、自动错误隔离
- 运维 event 管理（异步决策）
- 树状资源组

## Function Instance（未来版本）

当前的 OPTask 原语将在未来版本中被 Function Instance（fun_instance）取代。
fun_instance 将调度原语从命令式的"在某节点执行某脚本"降级为纯函数调用
`exec(funid, params)`，使调度器保持纯函数式语义——只做函数求值分配，
不理解业务语义。可变状态通过版本化 `node_state(id, version)` 消解，
计算结果通过 Named Object 全局缓存实现跨任务复用。

本调度器的纯函数式设计（确定性输入→确定性输出）与 fun_instance 模型天然契合，
届时主要变化集中在调度原语和执行器层，调度核心逻辑保持不变。

详细设计见：design/arch/使用function_instance实现分布式调度器.md

*/
#[warn(unused, unused_mut, dead_code)]
use anyhow::Result;
use buckyos_api::{
    alloc_still_valid, choose_node, model_engine_port, plan_activations, AppInstanceId,
    LedgerApp, ModelInstanceAlloc, ModelPool, NodeChoice, NodePools, PoolCap,
    ServiceInstanceState, ServiceState, SystemServiceId, BASE_APP_PORT,
    LOCAL_MODELS_UNIQUE_ID, MODEL_ENGINE_SERVICE_NAME,
};
use buckyos_kit::buckyos_get_unix_timestamp;
use log::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::Hash;

const SMALL_SYSTEM_NODE_COUNT: usize = 7;
// INSTANCE_ALIVE_TIME 不是“请求级”可用性 SLA，而是调度器层面的存活证明窗口。
// 调度器只关心“实例第一次被判定掉线”的时刻，因此允许真实访问失败与被宣告下线之间存在误差。
// 启动期调度器也会主动构造一次“假上报”来打破内核服务之间的启动依赖环。
const INSTANCE_ALIVE_TIME: u64 = 90;
const SERVICE_INFO_REFRESH_INTERVAL: u64 = 30;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum ServiceSpecType {
    Kernel,  //kernel service 无owner_user_id
    Service, //系统服务
    App,     // 无状态的app服务，有owner_user_id
}

impl ServiceSpecType {
    pub fn is_app_like(&self) -> bool {
        matches!(self, ServiceSpecType::App)
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum ServiceSpecState {
    New,          //刚刚添加是这个状态， 调度器会试图将这个状态的Spec，变成Deployed
    Deployed,     // 调度器会努力保持有足够多的Instance
    DeployFailed, //调度器标记为部署失败，所有的Instance都会被删除
    Abnormal,     //调度器标记为异常，不会构造ServiceInfo,也不会主动回收Instance
    Disable,      //运维手工Disable,所有的Instance都会被Disable（不会回收）
    //Removing,// 调度器处理Deleted时，发根据某些逻辑需要做一些长时间的处理
    Deleted, //运维手工调用删除，调度器会尝试回收所有相关的Instance
}

impl Default for ServiceSpecState {
    fn default() -> Self {
        ServiceSpecState::New
    }
}

impl fmt::Display for ServiceSpecState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = match self {
            ServiceSpecState::New => "New",
            ServiceSpecState::Deployed => "Deployed",
            ServiceSpecState::DeployFailed => "DeployFailed",
            ServiceSpecState::Abnormal => "Abnormal",
            ServiceSpecState::Disable => "Disable",
            ServiceSpecState::Deleted => "Deleted",
        };
        write!(f, "{value}")
    }
}

impl ServiceSpecState {
    pub fn to_config_state(&self) -> Result<ServiceState> {
        match self {
            ServiceSpecState::New => Ok(ServiceState::New),
            ServiceSpecState::Deployed => Ok(ServiceState::Running),
            ServiceSpecState::Disable => Ok(ServiceState::Stopped),
            ServiceSpecState::Deleted => Ok(ServiceState::Deleted),
            ServiceSpecState::DeployFailed | ServiceSpecState::Abnormal => Err(anyhow::anyhow!(
                "cannot persist scheduler-only service state {} to config",
                self
            )),
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum InstanceState {
    Prepare,
    Running,
    Suspended,
    Deleted,
}

impl From<String> for InstanceState {
    fn from(s: String) -> Self {
        let s = s.to_lowercase();
        match s.as_str() {
            "prepare" => InstanceState::Prepare,
            "running" => InstanceState::Running,
            "suspended" => InstanceState::Suspended,
            "deleted" => InstanceState::Deleted,
            _ => InstanceState::Prepare,
        }
    }
}

impl From<ServiceInstanceState> for InstanceState {
    fn from(state: ServiceInstanceState) -> Self {
        match state {
            ServiceInstanceState::Started => InstanceState::Running,
            _ => InstanceState::Suspended,
        }
    }
}

impl ToString for InstanceState {
    fn to_string(&self) -> String {
        match self {
            InstanceState::Prepare => "prepare".to_string(),
            InstanceState::Running => "running".to_string(),
            InstanceState::Suspended => "suspended".to_string(),
            InstanceState::Deleted => "deleted".to_string(),
        }
    }
}

impl From<String> for ServiceSpecState {
    fn from(s: String) -> Self {
        match s.as_str() {
            "New" => ServiceSpecState::New,
            "Deployed" => ServiceSpecState::Deployed,
            "DeployFailed" => ServiceSpecState::DeployFailed,
            "Abnormal" => ServiceSpecState::Abnormal,
            "Unavailable" => ServiceSpecState::Disable,
            "Deleted" => ServiceSpecState::Deleted,
            _ => ServiceSpecState::Disable,
        }
    }
}

impl From<ServiceState> for ServiceSpecState {
    fn from(state: ServiceState) -> Self {
        match state {
            ServiceState::New => ServiceSpecState::New,
            ServiceState::Running => ServiceSpecState::Deployed,
            ServiceState::Stopped => ServiceSpecState::Disable,
            ServiceState::Stopping => ServiceSpecState::Disable,
            ServiceState::Restarting => ServiceSpecState::Abnormal,
            ServiceState::Updating => ServiceSpecState::Abnormal,
            ServiceState::Deleted => ServiceSpecState::Deleted,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UserItem {
    pub userid: String,
    pub user_type: buckyos_api::UserType,
    /// System user group ids the account belongs to.
    #[serde(default)]
    pub groups: Vec<String>,
    pub res_pool_id: Option<String>, //资源池id，为None时表示未指定资源池
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ServiceSpec {
    pub id: String, //format!("{}@{}", app_id, owner_id)
    pub app_id: String,
    pub app_index: u16,
    pub owner_id: String, //kernel service的owner_id是root
    pub spec_type: ServiceSpecType,
    pub state: ServiceSpecState,
    pub best_instance_count: u32,
    pub need_container: bool,

    pub required_cpu_mhz: u32,
    pub required_memory: u64,
    pub required_gpu_tflops: f32,
    pub required_gpu_mem: u64,
    // 亲和性规则
    pub node_affinity: Option<String>,
    pub network_affinity: Option<String>,

    pub service_ports_config: HashMap<String, u16>,
    /// Set for a `model` App: only the model pass places and starts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelAppSpec>,
}

impl ServiceSpec {
    pub fn is_disabled_system_service(&self) -> bool {
        !self.spec_type.is_app_like() && self.state == ServiceSpecState::Disable
    }

    /// The spec as the generic path sees it (other specs' instances, the policy): a model App's
    /// state and demand change with every load, so of those only its deletion counts there.
    pub fn generic_part(&self) -> ServiceSpec {
        let mut spec = self.clone();
        if spec.model.is_some() {
            spec.model = Some(ModelAppSpec::default());
            if spec.state != ServiceSpecState::Deleted {
                spec.state = ServiceSpecState::Disable;
            }
        }
        spec
    }
}

/// A `model` App spec as the model pass sees it.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct ModelAppSpec {
    /// From the spec's `model` section; None until local-models fills it.
    #[serde(default)]
    pub demand: Option<ModelDemand>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ModelDemand {
    pub need_mb: u64,
    /// The part of `need_mb` a wholly-on-GPU run keeps in system memory.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub need_host_mb: u64,
    pub device: String,
    /// When local-models asked for running: first come first served.
    pub requested_at: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// A node's `model_runtime`: the pools of its `status`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct NodeModelRuntime {
    /// `model_node_usable`: local models on there (`settings`) and the device Ready.
    pub enabled: bool,
    pub pools: Vec<ModelPool>,
}

/// An instance of a `model` App.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ModelReplica {
    /// The node config entry's allocation, without the spec copy.
    #[serde(default)]
    pub alloc: Option<ModelInstanceAlloc>,
    /// The node config entry is what the spec asks for (the entry is rewritten otherwise).
    pub in_sync: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum OPTaskBody {
    NodeInitBaseService,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum OPTaskState {
    New,
    Running,
    Done,
    Failed,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OPTask {
    pub id: String,
    pub creator_id: Option<String>, //为None说明创建者是Scheduler
    pub body: OPTaskBody,
    pub create_time: u64,
    pub create_step_id: u64,
    pub max_timeout_sec: u64,
    pub status: OPTaskState,
    pub start_time: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NodeResource {
    pub total_capacity: u64,
    pub used_capacity: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum NodeType {
    OOD,
    Server,
    Desktop,       //PC + lattop
    Mobile,        //phone + tablet
    Sensor,        //sensor,
    IoTController, //iot controller
    UnknownClient(String),
}

impl From<String> for NodeType {
    fn from(s: String) -> Self {
        match s.as_str() {
            "ood" => NodeType::OOD,
            "server" => NodeType::Server,
            "desktop" => NodeType::Desktop,
            "mobile" => NodeType::Mobile,
            "sensor" => NodeType::Sensor,
            "controller" => NodeType::IoTController,
            _ => NodeType::UnknownClient(s),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NodeItem {
    pub id: String,
    pub node_type: NodeType,
    //pub name: String,
    // 节点标签，用于亲和性匹配
    pub labels: Vec<String>,
    pub network_zone: String,
    pub support_container: bool,

    //Node的可变状态
    pub state: NodeState,

    pub available_cpu_mhz: u32,    //available mhz
    pub total_cpu_mhz: u32,        //total mhz
    pub available_memory: u64,     //bytes
    pub total_memory: u64,         //bytes
    pub available_gpu_memory: u64, //bytes
    pub total_gpu_memory: u64,     //bytes
    pub gpu_tflops: f32,           //tflops

    pub resources: HashMap<String, NodeResource>,
    pub op_tasks: Vec<OPTask>,
    /// Model pools live here, not in `resources` (thunk_runner reads those as its capacity).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_runtime: Option<NodeModelRuntime>,
}

#[derive(PartialEq, Clone, Debug, Serialize, Deserialize)]
pub enum NodeState {
    New,
    Prepare,     //new->ready的准备阶段
    Ready,       //正常可用
    Abnormal,    //存在异常
    Unavailable, //不可用
    Removing,    //正在移除
    Deleted,     //已删除
}

impl fmt::Display for NodeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status_str = match self {
            NodeState::New => "New",
            NodeState::Prepare => "Prepare",
            NodeState::Ready => "Ready",
            NodeState::Abnormal => "Abnormal",
            NodeState::Unavailable => "Unavailable",
            NodeState::Removing => "Removing",
            NodeState::Deleted => "Deleted",
        };
        write!(f, "{}", status_str)
    }
}

impl From<String> for NodeState {
    fn from(s: String) -> Self {
        match s.as_str() {
            "New" => NodeState::New,
            "Prepare" => NodeState::Prepare,
            "Ready" => NodeState::Ready,
            "Abnormal" => NodeState::Abnormal,
            "Unavailable" => NodeState::Unavailable,
            "Removing" => NodeState::Removing,
            "Deleted" => NodeState::Deleted,
            _ => NodeState::New,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ReplicaInstance {
    pub node_id: String,
    pub spec_id: String, //service_name or app_id
    pub res_limits: HashMap<String, f64>,
    pub replica_key: ReplicaKey,
    // last_update_time 表示“最近一次可接受的存活证明时间”。
    // 它既可能来自真实 runtime 心跳，也可能来自启动期调度器注入的 bootstrap 假上报。
    // 这里刻意不把它等同于“服务自行声明的心跳时间”。
    pub last_update_time: u64,
    pub state: InstanceState,
    pub service_ports: HashMap<String, u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelReplica>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum ReplicaServiceIdentity {
    App { app_instance_id: AppInstanceId },
    System { service_id: SystemServiceId },
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct ReplicaKey {
    pub service: ReplicaServiceIdentity,
    pub node_id: String,
}

impl ReplicaKey {
    pub fn for_spec(spec: &ServiceSpec, node_id: impl Into<String>) -> Result<Self> {
        let service = if spec.spec_type.is_app_like() {
            ReplicaServiceIdentity::App {
                app_instance_id: spec.id.parse().map_err(anyhow::Error::msg)?,
            }
        } else {
            ReplicaServiceIdentity::System {
                service_id: SystemServiceId::parse(spec.id.clone()).map_err(anyhow::Error::msg)?,
            }
        };
        Ok(Self {
            service,
            node_id: node_id.into(),
        })
    }

    pub fn app_instance_id(&self) -> Option<&AppInstanceId> {
        match &self.service {
            ReplicaServiceIdentity::App { app_instance_id } => Some(app_instance_id),
            ReplicaServiceIdentity::System { .. } => None,
        }
    }

    pub fn spec_id(&self) -> String {
        match &self.service {
            ReplicaServiceIdentity::App { app_instance_id } => app_instance_id.to_string(),
            ReplicaServiceIdentity::System { service_id } => service_id.to_string(),
        }
    }
}

impl fmt::Display for ReplicaKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.spec_id(), self.node_id)
    }
}

impl Serialize for ReplicaKey {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for ReplicaKey {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        let (service, node_id) = value
            .rsplit_once('@')
            .ok_or_else(|| serde::de::Error::custom("ReplicaKey must contain node_id"))?;
        let service = match service.parse::<AppInstanceId>() {
            Ok(app_instance_id) => ReplicaServiceIdentity::App { app_instance_id },
            Err(_) => ReplicaServiceIdentity::System {
                service_id: SystemServiceId::parse(service.to_string())
                    .map_err(serde::de::Error::custom)?,
            },
        };
        Ok(Self {
            service,
            node_id: node_id.to_string(),
        })
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum ServiceInfo {
    SingleInstance(ReplicaInstance),
    RandomCluster(HashMap<ReplicaKey, (u32, ReplicaInstance)>),
}

impl ServiceInfo {
    fn has_instance(&self) -> bool {
        match self {
            ServiceInfo::SingleInstance(_) => true,
            ServiceInfo::RandomCluster(cluster) => !cluster.is_empty(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum SchedulerAction {
    ChangeNodeStatus(String, NodeState),
    ChangeServiceStatus(String, ServiceSpecState),
    InstanceReplica(ReplicaInstance),
    UpdateInstance(ReplicaKey, ReplicaInstance),
    RemoveInstance(String, ReplicaKey),
    UpdateServiceInfo(String, ServiceInfo),
    /// Drops the instance's node config entry (a suspended model instance moved to another node).
    DropInstance(ReplicaKey),
}
pub fn parse_spec_id(spec_id: &str) -> Result<(String, String)> {
    if let Ok(app_instance_id) = spec_id.parse::<AppInstanceId>() {
        return Ok((
            app_instance_id.app_id().to_string(),
            app_instance_id.owner_user_id().to_string(),
        ));
    }
    return Ok((spec_id.to_string(), "root".to_string()));
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NodeScheduler {
    schedule_step_id: u64,
    pub users: HashMap<String, UserItem>,
    pub default_user_id: String,
    pub nodes: HashMap<String, NodeItem>,
    pub specs: HashMap<String, ServiceSpec>,

    pub replica_instances: HashMap<ReplicaKey, ReplicaInstance>,
    pub service_infos: HashMap<String, ServiceInfo>,
    #[serde(default)]
    pub service_info_refresh_times: HashMap<String, u64>,
    pub schedule_time: u64,
}

impl NodeScheduler {
    pub fn new_empty(step_id: u64) -> Self {
        Self {
            schedule_step_id: step_id,
            users: HashMap::new(),
            default_user_id: "".to_string(),
            nodes: HashMap::new(),
            specs: HashMap::new(),
            replica_instances: HashMap::new(),
            service_infos: HashMap::new(),
            service_info_refresh_times: HashMap::new(),
            schedule_time: buckyos_get_unix_timestamp(),
        }
    }

    pub fn add_user(&mut self, user: UserItem) {
        if self.default_user_id.is_empty() {
            self.default_user_id = user.userid.clone();
        }
        self.users.insert(user.userid.clone(), user);
    }

    pub fn add_node(&mut self, node: NodeItem) {
        self.nodes.insert(node.id.clone(), node);
    }

    pub fn add_service_spec(&mut self, spec: ServiceSpec) {
        self.specs.insert(spec.id.clone(), spec);
    }

    pub fn get_service_spec(&self, spec_id: &str) -> Option<&ServiceSpec> {
        self.specs.get(spec_id)
    }

    pub fn is_system_service_disabled(&self, id: &str) -> bool {
        self.get_service_spec(id)
            .is_some_and(ServiceSpec::is_disabled_system_service)
    }

    pub fn get_replica_instance(&self, key: &ReplicaKey) -> Option<&ReplicaInstance> {
        self.replica_instances.get(key)
    }

    pub fn add_replica_instance(&mut self, instance: ReplicaInstance) {
        let key = instance.replica_key.clone();
        self.replica_instances.insert(key, instance);
    }

    pub fn needs_snapshot_persist(&self, last_snapshot: Option<&NodeScheduler>) -> bool {
        let Some(last_snapshot) = last_snapshot else {
            return true;
        };

        self.default_user_id != last_snapshot.default_user_id
            || self.users != last_snapshot.users
            || self.nodes != last_snapshot.nodes
            || self.specs != last_snapshot.specs
            || self.replica_instances != last_snapshot.replica_instances
            || self.service_infos != last_snapshot.service_infos
            || self.service_info_refresh_times != last_snapshot.service_info_refresh_times
    }

    #[cfg(test)]
    pub fn remove_service_spec(&mut self, spec_id: &str) {
        self.specs.remove(spec_id);
    }

    #[cfg(test)]
    pub fn update_service_spec_state(&mut self, spec_id: &str, state: ServiceSpecState) {
        if let Some(spec) = self.specs.get_mut(spec_id) {
            spec.state = state;
        }
    }

    pub fn schedule(
        &mut self,
        last_snapshot: Option<&NodeScheduler>,
    ) -> Result<Vec<SchedulerAction>> {
        let mut actions = Vec::new();
        // Runs every round (5 s): the full input goes to debug only.
        debug!("-------------NODE--------------");
        for (node_id, node) in self.nodes.iter() {
            debug!("- {}:{:?}", node_id, node);
        }
        debug!("-------------SERVICE_SPEC--------------");
        for (spec_id, spec) in self.specs.iter() {
            debug!("- {}:{:?}", spec_id, spec);
        }

        if self.nodes.is_empty() {
            return Err(anyhow::anyhow!("No nodes found"));
        }
        // Step1. review node (资源池)
        let is_small_system = self.nodes.len() <= SMALL_SYSTEM_NODE_COUNT;
        let node_actions = self.resort_nodes()?;
        actions.extend(node_actions);
        if !actions.is_empty() && is_small_system {
            // 为了降低复杂度,在系统规模较小时,如果第一个阶段存在动作,则跳过第二阶段,防止复杂度的重叠.
            // TODO:是否会带来问题?
            info!("Small system, skip review replica instance when have node actions");
            return Ok(actions);
        }

        // Step2. 处理service_spec的实例化与反实例化
        if self.is_spec_changed(last_snapshot) || self.has_app_instances_to_resume() {
            debug!("spec changed, schedule spec change");
            let spec_actions = self.schedule_spec_change()?;
            actions.extend(spec_actions);
        }
        actions.extend(self.schedule_models());
        // Step3. 优化instance的资源使用

        // Step4. 计算service_info
        let service_spec_actions = self.calc_service_infos(last_snapshot)?;
        actions.extend(service_spec_actions);
        // The written keys are logged at info by schedule_loop.
        debug!("-------------RESULT ACTIONS--------------");
        for action in actions.iter() {
            debug!("- {:?}", action);
        }
        Ok(actions)
    }

    fn calc_service_infos(
        &mut self,
        last_snapshot: Option<&NodeScheduler>,
    ) -> Result<Vec<SchedulerAction>> {
        let now = buckyos_get_unix_timestamp();
        let mut actions = Vec::new();
        let last_service_infos = last_snapshot.map(|snapshot| &snapshot.service_infos);
        let last_refresh_times = last_snapshot.map(|snapshot| &snapshot.service_info_refresh_times);

        // spec_id → instances 倒排索引，将 O(S×I) 降为 O(S+I)
        let mut spec_instances: HashMap<&str, Vec<&ReplicaInstance>> = HashMap::new();
        for instance in self.replica_instances.values() {
            spec_instances
                .entry(instance.spec_id.as_str())
                .or_default()
                .push(instance);
        }

        let models_disabled = self.is_system_service_disabled(LOCAL_MODELS_UNIQUE_ID);
        for (spec_id, spec) in self.specs.iter() {
            let disabled = spec.is_disabled_system_service() || (spec.model.is_some() && models_disabled);
            let mut info_map = HashMap::new();

            if let Some(instances) = spec_instances.get(spec_id.as_str()).filter(|_| !disabled) {
                for instance in instances {
                    if instance.state == InstanceState::Running {
                        // 调度器只基于“最近一次存活证明”决定是否继续对外发布 service_info。
                        // 这里允许存在检测误差：实例真实失联与调度器宣告下线之间不要求严格同步。（也无法做到)
                        // 对应用来说，调度器返回服务可用时，如果访问失败可以尝试重试
                        // 如果调度器返回服务不可用，应用使用服务的接口应直接返回失败
                        if now - instance.last_update_time < INSTANCE_ALIVE_TIME {
                            info_map
                                .insert(instance.replica_key.clone(), (100, (*instance).clone()));
                        } else {
                            warn!(
                                "spec_id:{} instance:{} is not alive",
                                spec_id, instance.replica_key
                            );
                        }
                    }
                }
            }

            if info_map.is_empty() && !disabled {
                warn!("spec_id:{} NO running instance", spec_id);
            }

            let new_info = if info_map.len() == 1 {
                let (_, instance) = info_map.values().next().unwrap();
                ServiceInfo::SingleInstance(instance.clone())
            } else {
                ServiceInfo::RandomCluster(info_map)
            };

            let old_info = last_service_infos.and_then(|infos| infos.get(spec_id));
            let old_refresh_time = last_refresh_times
                .and_then(|times| times.get(spec_id))
                .copied()
                .or_else(|| {
                    old_info.map(|_| {
                        last_snapshot
                            .map(|snapshot| snapshot.schedule_time)
                            .unwrap_or(0)
                    })
                })
                .unwrap_or(0);
            let is_need_update = match old_info {
                Some(old) => old != &new_info,
                None => true,
            };
            // While the info lists no instance the Gateway answers 503 for the
            // service, so its return is not held back. After a restart the first
            // round often sees only expired reports and publishes such an info.
            let is_back = new_info.has_instance() && old_info.is_some_and(|old| !old.has_instance());
            let refresh_time = if is_need_update {
                // A refresh time ahead of the clock (the clock was set back) is
                // stale, not recent: otherwise the info would freeze until then.
                if !disabled
                    && !is_back
                    && old_info.is_some()
                    && old_refresh_time <= now
                    && now - old_refresh_time < SERVICE_INFO_REFRESH_INTERVAL
                {
                    debug!(
                        "spec_id:{} skip service_info refresh, last_refresh={} now={} interval={}",
                        spec_id, old_refresh_time, now, SERVICE_INFO_REFRESH_INTERVAL
                    );
                    if let Some(old_info) = old_info {
                        self.service_infos.insert(spec_id.clone(), old_info.clone());
                    }
                    self.service_info_refresh_times
                        .insert(spec_id.clone(), old_refresh_time);
                    continue;
                }
                actions.push(SchedulerAction::UpdateServiceInfo(
                    spec_id.clone(),
                    new_info.clone(),
                ));
                debug!("spec_id:{} calc new service info: {:?}", spec_id, new_info);
                now
            } else {
                old_refresh_time
            };
            self.service_info_refresh_times
                .insert(spec_id.clone(), if disabled { 0 } else { refresh_time });
            self.service_infos.insert(spec_id.clone(), new_info);
        }
        Ok(actions)
    }

    pub fn resort_nodes(&mut self) -> Result<Vec<SchedulerAction>> {
        let mut node_actions = Vec::new();
        // TOD: 根据Node的status进行排序
        let node_ids: Vec<String> = self.nodes.keys().cloned().collect();
        for node_id in node_ids {
            if let Some(node) = self.nodes.get(&node_id) {
                // 1. 检查已有op tasks的完成情况，该部分可能会对可用Node进行一些标记
                self.check_node_op_tasks(node, &mut node_actions)?;
            }

            if let Some(node_mut) = self.nodes.get_mut(&node_id) {
                // 2. 处理新node的初始化
                match node_mut.state {
                    NodeState::New => {
                        // 由调度器控制node进入初始化准备状态
                        node_mut.state = NodeState::Prepare;
                        node_actions.push(SchedulerAction::ChangeNodeStatus(
                            node_mut.id.clone(),
                            NodeState::Prepare,
                        ));
                    }
                    NodeState::Removing => {
                        // TODO:由调度器控制node 处理移除任务
                        node_mut.state = NodeState::Deleted;
                        node_actions.push(SchedulerAction::ChangeNodeStatus(
                            node_mut.id.clone(),
                            NodeState::Deleted,
                        ));
                    }
                    _ => {}
                }
            }
        }

        Ok(node_actions)
    }

    pub fn schedule_spec_change(&mut self) -> Result<Vec<SchedulerAction>> {
        let mut scheduler_actions = Vec::new();
        // 影子资源账本：每次分配后扣减可用资源，防止同一轮调度中多个 spec 被分配到同一节点导致超卖
        let mut shadow_nodes: Vec<NodeItem> = self
            .nodes
            .values()
            .filter(|node| node.state == NodeState::Ready)
            .cloned()
            .collect();

        let spec_ids: Vec<String> = self.specs.keys().cloned().collect();

        for spec_id in spec_ids {
            let spec_snapshot = match self.specs.get(&spec_id) {
                Some(spec) => spec.clone(),
                None => continue,
            };
            if spec_snapshot.model.is_some() && spec_snapshot.state != ServiceSpecState::Deleted {
                continue;
            }
            match spec_snapshot.state {
                ServiceSpecState::New | ServiceSpecState::Deployed => {
                    let new_instances =
                        self.reconcile_spec_instances(&spec_snapshot, &mut shadow_nodes)?;
                    for instance in new_instances {
                        self.replica_instances
                            .insert(instance.replica_key.clone(), instance.clone());
                        scheduler_actions.push(SchedulerAction::InstanceReplica(instance));
                    }
                    if spec_snapshot.state == ServiceSpecState::New {
                        if let Some(spec_mut) = self.specs.get_mut(&spec_id) {
                            spec_mut.state = ServiceSpecState::Deployed;
                        }
                        scheduler_actions.push(SchedulerAction::ChangeServiceStatus(
                            spec_id.clone(),
                            ServiceSpecState::Deployed,
                        ));
                    }
                }
                ServiceSpecState::Deleted => {
                    let instance_ids: Vec<ReplicaKey> = self
                        .replica_instances
                        .iter()
                        .filter(|(_, instance)| instance.spec_id == spec_id)
                        .map(|(replica_key, _)| replica_key.clone())
                        .collect();
                    if instance_ids.is_empty() {
                        warn!(
                            "spec_id:{} instance not found,no instance uninstance",
                            spec_id
                        );
                    }
                    for replica_key in instance_ids {
                        if let Some(instance) = self.replica_instances.remove(&replica_key) {
                            info!(
                                "will remove instance: {} @ node: {}, spec_id:{}",
                                instance.replica_key, &instance.node_id, &instance.spec_id
                            );
                            scheduler_actions.push(SchedulerAction::RemoveInstance(
                                instance.spec_id.clone(),
                                instance.replica_key.clone(),
                            ));
                        }
                    }
                    //TODO:现在没有删除中的状态
                    if let Some(spec_mut) = self.specs.get_mut(&spec_id) {
                        spec_mut.state = ServiceSpecState::Deleted;
                    }
                    scheduler_actions.push(SchedulerAction::ChangeServiceStatus(
                        spec_id.clone(),
                        ServiceSpecState::Deleted,
                    ));
                }
                ServiceSpecState::Disable => {
                    if !spec_snapshot.spec_type.is_app_like() {
                        continue;
                    }

                    let instance_ids: Vec<ReplicaKey> = self
                        .replica_instances
                        .iter()
                        .filter(|(_, instance)| {
                            instance.spec_id == spec_id
                                && instance.state != InstanceState::Suspended
                                && instance.state != InstanceState::Deleted
                        })
                        .map(|(replica_key, _)| replica_key.clone())
                        .collect();

                    for replica_key in instance_ids {
                        if let Some(instance) = self.replica_instances.get_mut(&replica_key) {
                            info!(
                                "will stop instance: {} @ node: {}, spec_id:{}",
                                instance.replica_key, &instance.node_id, &instance.spec_id
                            );
                            instance.state = InstanceState::Suspended;
                            scheduler_actions.push(SchedulerAction::UpdateInstance(
                                instance.replica_key.clone(),
                                instance.clone(),
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(scheduler_actions)
    }

    fn is_spec_changed(&self, last_snapshot: Option<&NodeScheduler>) -> bool {
        let Some(last) = last_snapshot else {
            return true;
        };

        if self.specs.len() != last.specs.len() {
            return true;
        }

        for (spec_id, spec) in &self.specs {
            match last.specs.get(spec_id) {
                None => return true,
                Some(last_spec) => {
                    let (spec, last_spec) = (spec.generic_part(), last_spec.generic_part());
                    if spec.state != last_spec.state
                        || spec.best_instance_count != last_spec.best_instance_count
                        || spec.required_cpu_mhz != last_spec.required_cpu_mhz
                        || spec.required_memory != last_spec.required_memory
                        || spec.node_affinity != last_spec.node_affinity
                        || spec.need_container != last_spec.need_container
                        || spec.network_affinity != last_spec.network_affinity
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn has_app_instances_to_resume(&self) -> bool {
        self.specs.values().any(|spec| {
            spec.spec_type.is_app_like()
                && spec.model.is_none()
                && matches!(
                    spec.state,
                    ServiceSpecState::New | ServiceSpecState::Deployed
                )
                && self.replica_instances.values().any(|instance| {
                    instance.spec_id == spec.id && instance.state == InstanceState::Suspended
                })
                && self
                    .replica_instances
                    .values()
                    .filter(|instance| {
                        instance.spec_id == spec.id && instance.state == InstanceState::Running
                    })
                    .count()
                    < spec.best_instance_count as usize
        })
    }

    fn reconcile_spec_instances(
        &self,
        spec_snapshot: &ServiceSpec,
        shadow_nodes: &mut Vec<NodeItem>,
    ) -> Result<Vec<ReplicaInstance>> {
        let existing_instances: Vec<ReplicaInstance> = self
            .replica_instances
            .values()
            .filter(|instance| {
                instance.spec_id == spec_snapshot.id && instance.state != InstanceState::Deleted
            })
            .cloned()
            .collect();
        let existing_count = existing_instances.len() as u32;
        let desired_count = spec_snapshot.best_instance_count;
        let mut reconciled_instances = Vec::new();
        if spec_snapshot.spec_type.is_app_like() {
            let running_count = existing_instances
                .iter()
                .filter(|instance| instance.state == InstanceState::Running)
                .count() as u32;
            let mut stopped_instances: Vec<_> = existing_instances
                .iter()
                .filter(|instance| instance.state == InstanceState::Suspended)
                .cloned()
                .collect();
            stopped_instances.sort_by(|left, right| left.node_id.cmp(&right.node_id));
            for mut instance in stopped_instances
                .into_iter()
                .take(desired_count.saturating_sub(running_count) as usize)
            {
                instance.state = InstanceState::Running;
                instance.last_update_time = 0;
                reconciled_instances.push(instance);
            }
        }
        if existing_count >= desired_count {
            info!(
                "spec_id:{} state:{} placement already satisfied existing={} desired={}",
                spec_snapshot.id, spec_snapshot.state, existing_count, desired_count
            );
            return Ok(reconciled_instances);
        }

        let existing_node_ids: HashSet<String> = existing_instances
            .iter()
            .map(|instance| instance.node_id.clone())
            .collect();
        let available_shadow_nodes: Vec<NodeItem> = shadow_nodes
            .iter()
            .filter(|node| !existing_node_ids.contains(&node.id))
            .cloned()
            .collect();
        let missing_count = desired_count - existing_count;
        let mut desired_spec = spec_snapshot.clone();
        desired_spec.best_instance_count = missing_count;

        let new_instances = self.create_replica_instance(&desired_spec, &available_shadow_nodes)?;
        for instance in &new_instances {
            if let Some(node) = shadow_nodes.iter_mut().find(|n| n.id == instance.node_id) {
                node.available_cpu_mhz = node
                    .available_cpu_mhz
                    .saturating_sub(spec_snapshot.required_cpu_mhz);
                node.available_memory = node
                    .available_memory
                    .saturating_sub(spec_snapshot.required_memory);
                node.available_gpu_memory = node
                    .available_gpu_memory
                    .saturating_sub(spec_snapshot.required_gpu_mem);
            }
        }

        info!(
            "spec_id:{} state:{} reconcile instances existing={} desired={} created={}",
            spec_snapshot.id,
            spec_snapshot.state,
            existing_count,
            desired_count,
            new_instances.len()
        );
        reconciled_instances.extend(new_instances);
        Ok(reconciled_instances)
    }

    /// The node model Apps go on: where `local-models` is placed (one instance per Zone).
    fn local_models_node(&self) -> std::result::Result<Option<String>, String> {
        if self.is_system_service_disabled(LOCAL_MODELS_UNIQUE_ID) {
            return Ok(None);
        }
        let mut nodes: Vec<&String> = self
            .replica_instances
            .values()
            .filter(|i| i.spec_id == LOCAL_MODELS_UNIQUE_ID && i.state != InstanceState::Deleted)
            .map(|i| &i.node_id)
            .collect();
        nodes.sort();
        nodes.dedup();
        if nodes.len() > 1 {
            return Err(buckyos_api::completed_install::pre_release_data(
                LOCAL_MODELS_UNIQUE_ID,
                format!("placed on {:?}", nodes),
                "one node",
            ));
        }
        Ok(nodes.first().map(|node| node.to_string()))
    }

    /// The model pass (`local-model-runtime-todo.md` §4.7), every round and apart from the
    /// generic path: binds each `model` App spec to a node by pool capacity, rebinds a
    /// suspended instance whose allocation no longer holds, keeps its node config entry in
    /// step with the spec, suspends stopped ones and starts requested ones, first come first
    /// served, when the node's ledger has room. Nothing here fails the round.
    fn schedule_models(&mut self) -> Vec<SchedulerAction> {
        let models_node = match self.local_models_node() {
            Ok(node) => node,
            Err(error) => {
                error!("model pass skipped: {}", error);
                return Vec::new();
            }
        };
        let mut model_nodes: Vec<NodePools> = self
            .nodes
            .values()
            .filter(|node| matches!(node.node_type, NodeType::OOD | NodeType::Server))
            .filter(|node| models_node.as_ref() == Some(&node.id))
            .filter_map(|node| {
                let runtime = node.model_runtime.as_ref()?;
                Some(NodePools {
                    node_id: node.id.clone(),
                    enabled: runtime.enabled,
                    pools: runtime.pools.iter().map(PoolCap::from).collect(),
                })
            })
            .collect();
        model_nodes.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        let pools_of = |node_id: &str| {
            model_nodes
                .iter()
                .find(|node| node.node_id == node_id && node.enabled)
                .map(|node| node.pools.clone())
        };

        let mut specs: Vec<(ServiceSpec, Option<ModelDemand>)> = self
            .specs
            .values()
            .filter(|spec| spec.state != ServiceSpecState::Deleted)
            .filter_map(|spec| Some((spec.clone(), spec.model.as_ref()?.demand.clone())))
            .collect();
        specs.sort_by(|a, b| a.0.id.cmp(&b.0.id));

        let mut actions = Vec::new();
        let mut written: Vec<ReplicaKey> = Vec::new();
        for (spec, demand) in &specs {
            // Like the generic path: a stopped spec suspends, other states leave a running one be.
            let must_stop = spec.state == ServiceSpecState::Disable || demand.is_none();
            let mut keys: Vec<(bool, ReplicaKey)> = self
                .replica_instances
                .values()
                .filter(|i| i.spec_id == spec.id && i.state != InstanceState::Deleted)
                .map(|i| (i.state != InstanceState::Running, i.replica_key.clone()))
                .collect();
            keys.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.node_id.cmp(&b.1.node_id)));
            for (_, extra) in keys.iter().skip(1) {
                if let Some(instance) = self.replica_instances.get_mut(extra) {
                    if instance.state == InstanceState::Running {
                        instance.state = InstanceState::Suspended;
                        written.push(extra.clone());
                    }
                }
            }
            let Some(demand) = demand else {
                if let Some((_, key)) = keys.first() {
                    let instance = self.replica_instances.get_mut(key).unwrap();
                    if instance.state == InstanceState::Running {
                        instance.state = InstanceState::Suspended;
                        written.push(key.clone());
                    }
                }
                continue;
            };
            let Some((_, key)) = keys.first().cloned() else {
                match choose_node(&model_nodes, demand.need_mb, demand.need_host_mb, &demand.device) {
                    Some(choice) => match model_replica(spec, demand, &choice) {
                        Ok(instance) => {
                            info!("model app {} bound to {} ({:?})", spec.id, choice.node_id, choice.placement.tier);
                            written.push(instance.replica_key.clone());
                            self.replica_instances.insert(instance.replica_key.clone(), instance);
                        }
                        Err(error) => warn!("model app {} cannot be bound: {}", spec.id, error),
                    },
                    None => info!(
                        "model app {} ({} MiB, device {}) fits no node, retry next round",
                        spec.id, demand.need_mb, demand.device
                    ),
                }
                continue;
            };
            let instance = self.replica_instances.get_mut(&key).unwrap();
            if instance.state == InstanceState::Running
                && (must_stop || models_node.as_ref() != Some(&instance.node_id))
            {
                instance.state = InstanceState::Suspended;
                written.push(key.clone());
            }
            let alloc_holds = instance
                .model
                .as_ref()
                .and_then(|m| m.alloc.as_ref())
                .zip(pools_of(&instance.node_id))
                .is_some_and(|(alloc, pools)| {
                    alloc_still_valid(&pools, alloc, demand.need_mb, demand.need_host_mb, &demand.device)
                });
            if instance.state != InstanceState::Running && !alloc_holds {
                let Some(choice) = choose_node(&model_nodes, demand.need_mb, demand.need_host_mb, &demand.device) else {
                    info!("model app {} no longer fits its allocation nor any node", spec.id);
                    continue;
                };
                let rebound = match model_replica(spec, demand, &choice) {
                    Ok(rebound) => rebound,
                    Err(error) => {
                        warn!("model app {} cannot be rebound: {}", spec.id, error);
                        continue;
                    }
                };
                info!("model app {} rebound {} -> {} ({:?})", spec.id, key.node_id, choice.node_id, choice.placement.tier);
                if rebound.replica_key != key {
                    self.replica_instances.remove(&key);
                    written.retain(|k| k != &key);
                    actions.push(SchedulerAction::DropInstance(key.clone()));
                }
                written.push(rebound.replica_key.clone());
                self.replica_instances.insert(rebound.replica_key.clone(), rebound);
            } else if instance.model.as_ref().is_some_and(|m| !m.in_sync) {
                written.push(key.clone());
            }
        }

        let mut node_ids: Vec<String> = self
            .replica_instances
            .values()
            .filter(|i| specs.iter().any(|(spec, _)| spec.id == i.spec_id))
            .map(|i| i.node_id.clone())
            .collect();
        node_ids.sort();
        node_ids.dedup();
        for node_id in node_ids {
            let Some(pools) = pools_of(&node_id) else { continue };
            let mut ledger = Vec::new();
            for instance in self.replica_instances.values() {
                if instance.node_id != node_id {
                    continue;
                }
                let Some((spec, Some(demand))) = specs.iter().find(|(spec, _)| spec.id == instance.spec_id) else {
                    continue;
                };
                let Some(alloc) = instance.model.as_ref().and_then(|m| m.alloc.as_ref()) else {
                    continue;
                };
                let running = instance.state == InstanceState::Running;
                if !running && !alloc_still_valid(&pools, alloc, demand.need_mb, demand.need_host_mb, &demand.device) {
                    continue;
                }
                ledger.push(LedgerApp {
                    app_id: spec.id.clone(),
                    reservations: if running {
                        alloc.held_reservations(demand.need_mb, demand.need_host_mb)
                    } else {
                        alloc.reservations.clone()
                    },
                    running,
                    wants_running: running || spec.state == ServiceSpecState::Deployed,
                    requested_at: demand.requested_at,
                });
            }
            for spec_id in plan_activations(&pools, &ledger) {
                let Some(instance) = self
                    .replica_instances
                    .values_mut()
                    .find(|i| i.node_id == node_id && i.spec_id == spec_id)
                else {
                    continue;
                };
                info!("model app {} activated on {}", spec_id, node_id);
                instance.state = InstanceState::Running;
                instance.last_update_time = 0;
                written.push(instance.replica_key.clone());
            }
        }

        written.sort_by_key(|key| key.to_string());
        written.dedup();
        for key in written {
            let Some(app_index) = self.specs.get(&key.spec_id()).map(|spec| spec.app_index) else {
                continue;
            };
            if let Some(instance) = self.replica_instances.get_mut(&key) {
                if let Some(model) = instance.model.as_mut() {
                    model.in_sync = true;
                }
                instance.service_ports = model_service_ports(app_index);
                actions.push(SchedulerAction::InstanceReplica(instance.clone()));
            }
        }
        actions
    }

    // 辅助函数
    fn check_node_op_tasks(
        &self,
        _node: &NodeItem,
        _actions: &mut Vec<SchedulerAction>,
    ) -> Result<()> {
        // TODO: 实现检查node的op tasks完成情况的逻辑
        Ok(())
    }

    fn alloc_replica_instance_port(
        &self,
        app_index: u16,
        service_name: &str,
        expose_port: Option<u16>,
    ) -> u16 {
        //TODO：调度器应该记录所有instance使用过的port,并保证不会返回已经使用过的port
        if service_name == "www" {
            if app_index == 0 {
                if expose_port.is_some() {
                    return expose_port.unwrap();
                }
                warn!(
                    "alloc_replica_instance_port: service_name: {} alloc instance port failed!",
                    service_name
                );
                return 0;
            }
            let port = app_index * 16 + BASE_APP_PORT;
            return if port == 10080 { port + 1 } else { port };
        }
        if expose_port.is_some() {
            return expose_port.unwrap();
        }
        warn!(
            "alloc_replica_instance_port: service_name: {} alloc instance port failed!",
            service_name
        );
        return 0;
    }

    fn create_replica_instance(
        &self,
        service_spec: &ServiceSpec,
        node_list: &Vec<NodeItem>,
    ) -> Result<Vec<ReplicaInstance>> {
        // 1. 过滤阶段
        let candidate_nodes: Vec<&NodeItem> = node_list
            .iter()
            .filter(|node| self.filter_node_for_instance(node, service_spec))
            .collect();

        if candidate_nodes.is_empty() {
            warn!(
                "spec_id:{} state:{} has no candidate nodes among {} shadow nodes",
                service_spec.id,
                service_spec.state,
                node_list.len()
            );
            return Err(anyhow::anyhow!("No suitable node found for service_spec"));
        }
        let candidate_node_count: u32 = candidate_nodes.len() as u32;

        // 2. 打分阶段
        let mut scored_nodes: Vec<(f64, &NodeItem)> = candidate_nodes
            .iter()
            .map(|node| (self.score_node(node, service_spec), *node))
            .collect();

        let instance_count: u32 =
            std::cmp::min(service_spec.best_instance_count, candidate_node_count);
        // 按分数降序排序
        scored_nodes.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());

        // 选择得分最高的instance_count个节点
        let selected_nodes: Vec<(f64, &NodeItem)> = scored_nodes
            .iter()
            .take(instance_count as usize)
            .map(|&(score, node)| (score, node))
            .collect();

        let mut instances = Vec::new();
        //alloc instance service ports
        let mut service_ports = HashMap::new();
        for (service_name, expose_port) in service_spec.service_ports_config.iter() {
            let service_port = self.alloc_replica_instance_port(
                service_spec.app_index,
                service_name,
                Some(*expose_port),
            );
            service_ports.insert(service_name.clone(), service_port);
        }
        //TODO: 将port alloc的逻辑，放到调度器内部?
        for (_, node) in selected_nodes.iter() {
            let replica_key = ReplicaKey::for_spec(service_spec, node.id.clone())?;
            instances.push(ReplicaInstance {
                node_id: node.id.clone(),
                spec_id: service_spec.id.clone(),
                res_limits: HashMap::new(),
                replica_key,
                // 启动期第一次调度时，很多服务还不能可靠依赖 service_info 上报链路。
                // 为了避免循环依赖，调度器在实例化时先注入一次 bootstrap 存活证明，
                // 让 service_info 能先被构造出来；后续再由真实心跳接管该时间戳。
                last_update_time: buckyos_get_unix_timestamp(),
                state: InstanceState::Running,
                service_ports: service_ports.clone(),
                model: None,
            });
        }
        Ok(instances)
    }

    //关键函数:根据service_spec的配置,过滤符合条件的node
    fn filter_node_for_instance(&self, node: &NodeItem, spec: &ServiceSpec) -> bool {
        // 1. 检查节点状态
        if node.state != NodeState::Ready {
            return false;
        }

        if node.node_type != NodeType::OOD && node.node_type != NodeType::Server {
            return false;
        }

        if spec.need_container && !node.support_container {
            return false;
        }

        // 2. 检查可用资源是否充足（available 而非 total，配合影子账本防止同轮超卖）
        if node.available_cpu_mhz < spec.required_cpu_mhz
            || node.available_memory < spec.required_memory
        {
            return false;
        }

        if node.available_gpu_memory < spec.required_gpu_mem
            || node.gpu_tflops < spec.required_gpu_tflops as f32
        {
            return false;
        }

        // 3. 检查亲和性
        if let Some(affinity) = &spec.node_affinity {
            if !node.labels.contains(affinity) {
                return false;
            }
        }

        true
    }

    fn score_node(&self, node: &NodeItem, spec: &ServiceSpec) -> f64 {
        let mut score = 0.0;

        // 1. 资源充足度评分 (分配后剩余比例越高，得分越高)
        if node.total_cpu_mhz > 0 {
            let cpu_ratio = (node.available_cpu_mhz as f64 - spec.required_cpu_mhz as f64)
                / node.total_cpu_mhz as f64;
            let mem_ratio = (node.available_memory as f64 - spec.required_memory as f64)
                / node.total_memory.max(1) as f64;
            score += (cpu_ratio + mem_ratio) / 2.0 * 100.0;
        }

        // 2. 负载均衡评分 (已用比例越低，得分越高——倾向 LeastAllocated / Spreading)
        if node.total_cpu_mhz > 0 {
            let idle_ratio = node.available_cpu_mhz as f64 / node.total_cpu_mhz as f64;
            score += idle_ratio * 50.0;
        }

        // 3. 网络亲和性评分
        if let Some(network_affinity) = &spec.network_affinity {
            if node.network_zone == *network_affinity {
                score += 30.0;
            }
        }

        score
    }
}

/// A model App instance serves one port, its engine's, inside the App's port block.
pub fn model_service_ports(app_index: u16) -> HashMap<String, u16> {
    HashMap::from([(MODEL_ENGINE_SERVICE_NAME.to_string(), model_engine_port(app_index))])
}

/// A new, suspended instance of the model App `spec` where `choice` places it.
fn model_replica(spec: &ServiceSpec, demand: &ModelDemand, choice: &NodeChoice) -> Result<ReplicaInstance> {
    Ok(ReplicaInstance {
        node_id: choice.node_id.clone(),
        spec_id: spec.id.clone(),
        res_limits: HashMap::new(),
        replica_key: ReplicaKey::for_spec(spec, choice.node_id.clone())?,
        last_update_time: 0,
        state: InstanceState::Suspended,
        service_ports: model_service_ports(spec.app_index),
        model: Some(ModelReplica {
            alloc: Some(ModelInstanceAlloc::from_placement(
                &choice.placement,
                demand.need_mb,
                demand.need_host_mb,
                &demand.device,
            )),
            in_sync: true,
        }),
    })
}
