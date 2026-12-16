import currencies from "./currencies.json" with { type: "json" };

const text = (zh: string, en: string) => ({ zh, en });
const steps = [
  { title: text("去哪里，什么时候出发？", "Where and when?"), fields: ["/destination", "/month", "/days"],
    description: text("先选大致月份和天数，具体日期可以在筹备页再定。", "Pick a month and duration. Set exact dates later in Prepare.") },
  { title: text("和谁一起去？", "Who’s going?"), fields: ["/team_size", "/team_type"],
    description: text("用自己的话描述即可，稍后可以邀请同行者。", "Describe the group in your own words. You can invite people later.") },
  { title: text("订单与费用", "Bookings and expenses"), fields: ["/accounting", "/currency"],
    description: text("两种方式都可以管理预订进度、经办人和参与者。", "Both options track reservations, assignees and participants.") },
  { title: text("确认行程需求", "Review your plans"), fields: ["/note"] },
];

export const wizard = {
  steps: steps.map(({ title, description, fields }) => ({ title: title.en, description: description?.en, fields })),
};

export const creation = {
  steps,
  title_from: "/destination/name",
  title_suffix: text("之旅", " trip"),
  fields: {
    "/destination": { title: text("目的地", "Destination"), input: "name", placeholder: text("例如，京都和大阪", "Kyoto and Osaka") },
    "/month": { title: text("预计出行月份", "Approximate month"), input: "month" },
    "/days": { title: text("预计天数", "Number of days"), input: "number", placeholder: text("例如，5", "e.g. 5") },
    "/team_size": { title: text("团队人数", "Group size"), placeholder: text("例如，4 位大人和 2 个孩子", "Four adults and two children") },
    "/team_type": { title: text("团队性质和特点", "Group and preferences"), input: "textarea",
      placeholder: text("家庭出游，有老人和婴儿，希望少爬楼、午后能休息。也可以写同学团、朋友结伴等。", "A family with grandparents and a baby. Keep stairs to a minimum and leave time for naps.") },
    "/accounting": { title: text("需要记账吗？", "Track expenses?"), input: "choice", initial: "off",
      choices: {
        off: { title: text("不需要", "No"), description: text("只管理订单，隐藏金额和预算。", "Manage bookings without amounts or budgets.") },
        on: { title: text("需要记账", "Yes"), description: text("记录报价和实付，按币种核对预算。", "Track quotes, payments and budgets by currency.") },
      } },
    "/currency": { title: text("默认记账货币", "Default currency"), input: "currency", when: "/accounting", equals: "on",
      from: "/destination/name", aliases: currencies },
    "/note": { title: text("补充需求（选填）", "Additional requests (optional)"), input: "textarea", optional: true,
      placeholder: text("例如，想看海、每天晚点出发、喜欢水彩风格。请勿填写证件号或支付信息。", "Must-see places, pace or a preferred visual style. Leave out private documents and payment details.") },
  },
  summary: text("Agent 会补全地点、规划每日路线、准备设计素材并搭配页面风格。直接创建则保留需求，由你自己安排。",
    "Your Agent will add places, plan each day, prepare artwork and style the pages. Create directly to save the brief and plan it yourself."),
  prompt: text(
    "请使用 aiworkspace_template_dev，在下方已创建的团队旅行工作区完成第一版行程，直接写入并核对结果。先读 trip/summary、现有表和权限，保留手工修改。\n" +
    "1. 按出行月份、人数、团队特点和补充需求，在 places 补全景点、餐饮、交通和住宿候选。核实名称、地址、入口坐标和当地时区，不确定的信息标为待核实。\n" +
    "2. 按预计天数从 D0 起在 plan 编排每日路线，引用地点，写明交通方式、移动与停留时长，预留休息和备选方案。月份不是确切日期，保留相对日序。标出需预订项，遵守记账开关和默认货币。\n" +
    "3. 准备可用的封面、地点配图和路线素材，写入工作区并关联到相应地点或页面。\n" +
    "4. 结合目的地和季节调整整体配色、封面、地图与页面视觉风格，检查手机可读性。复查地图、行程和订单关联，返回页面链接与待确认事项。不得代订、支付、邀请成员或对外发布。",
    "Use aiworkspace_template_dev to complete and verify a first itinerary in the existing workspace below. Read trip/summary, sources and permissions first. Preserve manual edits.\n" +
    "1. Use the month, group, needs and notes to populate places with sights, food, transit and lodging options. Verify names, addresses, entrances, coordinates and local time zone. Flag uncertainties.\n" +
    "2. Build daily routes in plan over the requested duration starting at D0. Reference places, include transfers, durations, breaks and alternatives. Keep dates relative. Flag booking needs and honor expense tracking and currency.\n" +
    "3. Prepare usable cover, place and route artwork. Save it in the workspace and link it to the places and pages.\n" +
    "4. Style the cover, colors, map and pages for the destination and season. Check phone readability, map, itinerary and bookings. Return links and open questions. Do not book, pay, invite people or publish externally."),
};

export const setup = [
  { when: "/accounting", equals: "off", omit_cells: ["expenses-1"], omit_fields: { bookings: ["billing", "currency", "quote", "paid"] } },
  { when: "/accounting", equals: "on", defaults: { bookings: { currency: "/currency" }, expenses: { currency: "/currency" } } },
];
