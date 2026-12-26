//! Space's pages: every route of PLAN 6.4, in side bar order (P0.20). The columns after the icon are the page's templates
//! and the PLAN 12 phase that builds it for real. The phase is a planning judgement made from PLAN 12 and 5; it is not in
//! PLAN 6.4 itself, so the owner should check it when P0.20 is closed.

use rimelight_shell::routes::{self, Page};

use crate::{Columns, Route, Template as T};

rimelight_shell::pages! {
    /// Every page of the app, and the areas of its rail.
    pub const SITE: SiteMap<Columns> for Route, areas: &[
        routes::Area::new("home", "Home", "house"),
        routes::Area::new("chat", "Chat", "message-square"),
        routes::Area::new("projects", "Projects", "folder-kanban"),
        routes::Area::new("company", "Company", "building-complex"),
        routes::Area::new("people", "People", "users"),
        routes::Area::new("finance", "Finance", "landmark"),
        routes::Area::new("customers", "Customers", "headset"),
        routes::Area::new("operations", "Operations", "boxes"),
        routes::Area::new("analytics", "Analytics", "chart-column"),
        routes::Area::new("admin", "Admin", "shield"),
    ];
    // Home > Personal: Dashboard, Mail, Calendar, Tasks, Notebook, Canvas, in that order. Mail is one general page (`/mail`), and Calendar is `/calendar`; neither has sub-routes.
    Page::with("/home", "Dashboard", "layout-dashboard", Columns::new(&[T::Dash], 2)).in_area("home").in_section("Personal") => Home,
    Page::with("/mail", "Mail", "mail", Columns::new(&[T::Split], 4)).in_area("home").in_section("Personal") => Mail,
    Page::with("/calendar", "Calendar", "calendar-days", Columns::new(&[T::Cal], 2)).in_area("home").in_section("Personal") => Calendar,
    Page::with("/home/tasks", "Tasks", "list-checks", Columns::new(&[T::List], 2)).in_area("home").in_section("Personal") => HomeTasks,
    Page::with("/home/notebook", "Notebook", "notebook-pen", Columns::new(&[T::Split, T::Doc], 2)).in_area("home").in_section("Personal") => HomeNotebook,
    Page::with("/home/notebook/:id", "Note", "file-pen-line", Columns::new(&[T::Doc], 2)).in_area("home").in_section("Personal").under("/home/notebook") => HomeNotebookById(id) [id],
    Page::with("/home/canvases", "Canvas", "presentation", Columns::new(&[T::List], 2)).in_area("home").in_section("Personal") => HomeCanvases,
    Page::with("/home/canvases/:id", "Canvas", "presentation", Columns::new(&[T::Canvas], 2)).in_area("home").in_section("Personal").under("/home/canvases") => HomeCanvasesById(id) [id],
    Page::with("/home/assets", "Assets", "folder-open", Columns::new(&[T::List], 2)).in_area("home").in_section("Personal") => HomeAssets,
    // Home > Performance: Metrics, Feedbacks and Reviews, each a page of its own.
    Page::with("/home/performance/metrics", "Metrics", "gauge", Columns::new(&[T::Dash], 2)).in_area("home").in_section("Performance") => HomePerformanceMetrics,
    Page::with("/home/performance/feedbacks", "Feedbacks", "megaphone", Columns::new(&[T::List], 2)).in_area("home").in_section("Performance") => HomePerformanceFeedbacks,
    Page::with("/home/reviews", "Reviews", "clipboard-check", Columns::new(&[T::List], 2)).in_area("home").in_section("Performance") => HomeReviews,
    // Home > Time & Pay
    // Home > Time & Pay (owner direction 5). Payslips keep the existing route and row (no duplicate route).
    Page::with("/home/time", "Timesheet", "clock", Columns::new(&[T::Grid], 2)).in_area("home").in_section("Time & Pay") => HomeTime,
    Page::with("/people/payroll/payslips", "Payslips", "receipt", Columns::new(&[T::List], 8)).in_area("home").in_section("Time & Pay") => PeoplePayrollPayslips,
    // Chat > Chat
    // Chat (owner redefinition): the landing page is the only sidebar row. The three record routes have parameters, so
    // they are not sidebar rows; the UI lists the live conversations under the Chat section.
    Page::with("/chat", "Chat", "message-square", Columns::new(&[T::Chat], 3)).in_area("chat").in_section("Chat") => Chat,
    Page::with("/chat/channels/:id", "Channel", "hash", Columns::new(&[T::Chat], 3)).in_area("chat").in_section("Chat").under("/chat") => ChatChannelsById(id) [id],
    Page::with("/chat/chats/:id", "Chat with one person", "user-round", Columns::new(&[T::Chat], 3)).in_area("chat").in_section("Chat").under("/chat") => ChatChatsById(id) [id],
    Page::with("/chat/rooms/:id", "Room", "door-open", Columns::new(&[T::Chat], 3)).in_area("chat").in_section("Chat").under("/chat") => ChatRoomsById(id) [id],
    // Projects > Project
    Page::with("/p/:key", "Overview", "layout-dashboard", Columns::new(&[T::Dash], 5)).in_area("projects").in_section("Project") => Project(key) [key],
    Page::with("/p/:key/issues", "Issues", "circle-dot", Columns::new(&[T::List], 5)).in_area("projects").in_section("Project").under("/p/:key") => ProjectIssues(key) [key],
    Page::with("/p/:key/issues/:id", "Issue", "ticket", Columns::new(&[T::Detail], 5)).in_area("projects").in_section("Project").under("/p/:key/issues") => ProjectIssuesById(key, id) [key, id],
    // Canvases (owner, 2026-11-19): right after Issues in the project sidebar.
    Page::with("/p/:key/canvases", "Canvases", "presentation", Columns::new(&[T::List], 6)).in_area("projects").in_section("Project").under("/p/:key") => ProjectCanvases(key) [key],
    Page::with("/p/:key/canvases/:id", "Canvas", "presentation", Columns::new(&[T::Canvas], 6)).in_area("projects").in_section("Project").under("/p/:key/canvases") => ProjectCanvasesById(key, id) [key, id],
    // Assets (owner, 2026-12-04): the project drive, right under Canvases.
    Page::with("/p/:key/assets", "Assets", "folder-open", Columns::new(&[T::List], 6)).in_area("projects").in_section("Project").under("/p/:key") => ProjectAssets(key) [key],
    Page::with("/p/:key/timeline", "Timeline", "chart-no-axes-gantt", Columns::new(&[T::Timeline], 5)).in_area("projects").in_section("Project").under("/p/:key") => ProjectTimeline(key) [key],
    Page::with("/p/:key/calendar", "Project calendar", "calendar-days", Columns::new(&[T::Cal], 5)).in_area("projects").in_section("Project").under("/p/:key") => ProjectCalendar(key) [key],
    Page::with("/p/:key/roadmap", "Epics, releases and milestones", "map", Columns::new(&[T::Timeline], 5)).in_area("projects").in_section("Project").under("/p/:key") => ProjectRoadmap(key) [key],
    // Projects > Documents: one scope home per collection, then one page row per collection.
    Page::with("/p/:key/content", "Game content", "database", Columns::new(&[T::List], 6)).in_area("projects").in_section("Documents").under("/p/:key") => ProjectContent(key) [key],
    Page::with("/p/:key/content/releases", "Game releases", "rocket", Columns::new(&[T::List], 6)).in_area("projects").in_section("Documents").under("/p/:key/content") => ProjectContentReleases(key) [key],
    Page::with("/p/:key/content/suggestions", "Game suggestions", "message-square", Columns::new(&[T::List], 6)).in_area("projects").in_section("Documents").under("/p/:key/content") => ProjectContentSuggestions(key) [key],
    Page::with("/p/:key/content/shared", "Players' decks and guides", "users", Columns::new(&[T::List], 6)).in_area("projects").in_section("Documents").under("/p/:key/content") => ProjectContentShared(key) [key],
    Page::with("/p/:key/content/pages/:page", "Game page", "file-pen-line", Columns::new(&[T::Doc], 6)).in_area("projects").in_section("Documents").under("/p/:key/content") => ProjectContentPagesByPage(key, page) [key, page],
    Page::with("/p/:key/wiki", "Wiki", "book-open", Columns::new(&[T::Doc], 6)).in_area("projects").in_section("Documents").under("/p/:key") => ProjectWiki(key) [key],
    Page::with("/p/:key/blog", "Blog", "newspaper", Columns::new(&[T::Doc], 6)).in_area("projects").in_section("Documents").under("/p/:key") => ProjectBlog(key) [key],
    Page::with("/p/:key/docs", "Docs", "file-text", Columns::new(&[T::Doc], 6)).in_area("projects").in_section("Documents").under("/p/:key") => ProjectDocs(key) [key],
    Page::with("/p/:key/legal", "Legal", "scale", Columns::new(&[T::Doc], 6)).in_area("projects").in_section("Documents").under("/p/:key") => ProjectLegal(key) [key],
    Page::with("/p/:key/wiki/:page", "Wiki page", "file-pen-line", Columns::new(&[T::Doc], 6)).in_area("projects").in_section("Documents").under("/p/:key/wiki") => ProjectWikiByPage(key, page) [key, page],
    Page::with("/p/:key/blog/:page", "Blog post", "file-pen-line", Columns::new(&[T::Doc], 6)).in_area("projects").in_section("Documents").under("/p/:key/blog") => ProjectBlogByPage(key, page) [key, page],
    Page::with("/p/:key/docs/:page", "Doc page", "file-pen-line", Columns::new(&[T::Doc], 6)).in_area("projects").in_section("Documents").under("/p/:key/docs") => ProjectDocsByPage(key, page) [key, page],
    Page::with("/p/:key/legal/:page", "Legal page", "file-pen-line", Columns::new(&[T::Doc], 6)).in_area("projects").in_section("Documents").under("/p/:key/legal") => ProjectLegalByPage(key, page) [key, page],
    // Projects > Metrics
    // Projects > Metrics.
    Page::with("/p/:key/goals", "Goals and OKRs", "target", Columns::new(&[T::Tree], 5)).in_area("projects").in_section("Metrics").under("/p/:key") => ProjectGoals(key) [key],
    Page::with("/p/:key/workload", "Workload and capacity", "gauge", Columns::new(&[T::Timeline], 5)).in_area("projects").in_section("Metrics").under("/p/:key") => ProjectWorkload(key) [key],
    Page::with("/p/:key/reports", "Reports", "chart-column", Columns::new(&[T::Dash], 5)).in_area("projects").in_section("Metrics").under("/p/:key") => ProjectReports(key) [key],
    // Projects > Management
    Page::with("/p/:key/members", "Members", "users", Columns::new(&[T::List], 5)).in_area("projects").in_section("Management").under("/p/:key") => ProjectMembers(key) [key],
    Page::with("/p/:key/settings", "Settings", "settings", Columns::new(&[T::Form], 5)).in_area("projects").in_section("Management").under("/p/:key") => ProjectSettings(key) [key],
    // Projects > Code and assets
    Page::with("/p/:key/code/repos", "Repositories", "git-branch", Columns::new(&[T::List], 7)).in_area("projects").in_section("Code and assets").under("/p/:key") => ProjectCodeRepos(key) [key],
    Page::with("/p/:key/code/reviews", "Code reviews", "git-pull-request", Columns::new(&[T::List], 7)).in_area("projects").in_section("Code and assets").under("/p/:key") => ProjectCodeReviews(key) [key],
    Page::with("/p/:key/code/reviews/:id", "Code review", "git-merge", Columns::new(&[T::Review], 7)).in_area("projects").in_section("Code and assets").under("/p/:key/code/reviews") => ProjectCodeReviewsById(key, id) [key, id],
    Page::with("/p/:key/code/builds", "Pipelines", "play", Columns::new(&[T::List], 7).aliases(&["Builds", "Jobs"])).in_area("projects").in_section("Code and assets").under("/p/:key") => ProjectCodeBuilds(key) [key],
    Page::with("/p/:key/code/releases", "Releases", "rocket", Columns::new(&[T::List], 7)).in_area("projects").in_section("Code and assets").under("/p/:key") => ProjectCodeReleases(key) [key],
    // Projects > Team and equipment
    Page::with("/p/:key/inventory", "Allocated equipment", "package", Columns::new(&[T::List], 9)).in_area("projects").in_section("Team and equipment").under("/p/:key") => ProjectInventory(key) [key],
    // Company > Organisation
    // Company > Organisation (owner list): Locations, Departments, Teams, Employees, in that order. Teams holds the org
    // chart (no separate route). A location's detail page holds its rooms and org meetings (no separate rows or routes).
    // Employees is the people-finder for any employee to view colleagues (owner decision, SF.3). It is not the HR system of record, which lives in People > HR records (`/people/employee-records`, HR roles only).
    Page::with("/company/locations", "Locations", "map-pin", Columns::new(&[T::List], 8)).in_area("company").in_section("Organisation") => CompanyLocations,
    Page::with("/company/locations/:location", "Location", "map-pin", Columns::new(&[T::Detail], 8)).in_area("company").in_section("Organisation").under("/company/locations") => CompanyLocationsByLocation(location) [location],
    Page::with("/company/departments", "Departments", "building-complex", Columns::new(&[T::Tree], 8)).in_area("company").in_section("Organisation") => CompanyDepartments,
    Page::with("/company/teams", "Teams", "users", Columns::new(&[T::List, T::Tree], 8)).in_area("company").in_section("Organisation") => CompanyTeams,
    Page::with("/company/teams/:team", "Team", "users", Columns::new(&[T::Detail], 8)).in_area("company").in_section("Organisation").under("/company/teams") => CompanyTeamsByTeam(team) [team],
    Page::with("/company/teams/:team/wiki", "Team wiki", "file-text", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Organisation").under("/company/teams/:team") => CompanyTeamsByTeamWiki(team) [team],
    Page::with("/company/teams/:team/wiki/:page", "Team wiki page", "file-pen-line", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Organisation").under("/company/teams/:team/wiki") => CompanyTeamsByTeamWikiByPage(team, page) [team, page],
    Page::with("/company/departments/:dept/wiki", "Department wiki", "file-text", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Organisation").under("/company/departments") => CompanyDepartmentsByDeptWiki(dept) [dept],
    Page::with("/company/departments/:dept/wiki/:page", "Department wiki page", "file-pen-line", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Organisation").under("/company/departments/:dept/wiki") => CompanyDepartmentsByDeptWikiByPage(dept, page) [dept, page],
    Page::with("/company/employees", "Employees", "id-card", Columns::new(&[T::List], 8)).in_area("company").in_section("Organisation") => CompanyEmployees,
    Page::with("/company/employees/:user", "Profile", "user-round", Columns::new(&[T::Detail], 8)).in_area("company").in_section("Organisation").under("/company/employees") => CompanyEmployeesByUser(user) [user],
    // Company > Information
    // Company > Information (owner list): Knowledge Base, Learning.
    Page::with("/company/wiki", "Wiki", "book-open", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Information") => CompanyWiki,
    Page::with("/company/wiki/:page", "Wiki page", "file-pen-line", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Information").under("/company/wiki") => CompanyWikiByPage(page) [page],
    Page::with("/company/blog", "Blog", "newspaper", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Information") => CompanyBlog,
    Page::with("/company/blog/:page", "Blog post", "file-pen-line", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Information").under("/company/blog") => CompanyBlogByPage(page) [page],
    Page::with("/company/docs", "Docs", "file-text", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Information") => CompanyDocs,
    Page::with("/company/docs/:page", "Doc page", "file-pen-line", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Information").under("/company/docs") => CompanyDocsByPage(page) [page],
    Page::with("/company/legal", "Legal", "scale", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Information") => CompanyLegal,
    Page::with("/company/legal/:page", "Legal page", "file-pen-line", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Information").under("/company/legal") => CompanyLegalByPage(page) [page],
    Page::with("/company/assets", "Assets", "folder-open", Columns::new(&[T::List], 8)).in_area("company").in_section("Information") => CompanyAssets,
    Page::with("/company/learning", "Learning", "graduation-cap", Columns::new(&[T::List], 8)).in_area("company").in_section("Information") => CompanyLearning,
    Page::with("/company/learning/:course", "Course", "school", Columns::new(&[T::Doc], 8)).in_area("company").in_section("Information").under("/company/learning") => CompanyLearningByCourse(course) [course],
    // People > Overview
    Page::with("/people", "HR dashboard", "layout-dashboard", Columns::new(&[T::Dash], 8)).in_area("people").in_section("Overview") => People,
    Page::with("/people/onboarding", "Onboarding", "user-plus", Columns::new(&[T::Board], 8)).in_area("people").in_section("Overview") => PeopleOnboarding,
    Page::with("/people/offboarding", "Offboarding", "user-minus", Columns::new(&[T::Board], 8)).in_area("people").in_section("Overview") => PeopleOffboarding,
    // People > Time off and attendance
    Page::with("/people/time-off", "Time off", "tree-palm", Columns::new(&[T::List], 8)).in_area("people").in_section("Time off and attendance") => PeopleTimeOff,
    Page::with("/people/time-off/calendar", "Leave calendar", "calendar-range", Columns::new(&[T::Cal], 8)).in_area("people").in_section("Time off and attendance") => PeopleTimeOffCalendar,
    Page::with("/people/attendance", "Attendance and shifts", "clock", Columns::new(&[T::Timeline], 8)).in_area("people").in_section("Time off and attendance") => PeopleAttendance,
    Page::with("/people/timesheets", "Timesheet approval", "clipboard-check", Columns::new(&[T::Grid], 8)).in_area("people").in_section("Time off and attendance") => PeopleTimesheets,
    // People > Recruiting
    Page::with("/people/recruiting/jobs", "Requisitions and postings", "briefcase-business", Columns::new(&[T::List], 8)).in_area("people").in_section("Recruiting") => PeopleRecruitingJobs,
    Page::with("/people/recruiting/candidates", "Candidate pipeline", "user-search", Columns::new(&[T::Board], 8)).in_area("people").in_section("Recruiting") => PeopleRecruitingCandidates,
    Page::with("/people/recruiting/candidates/:id", "Candidate", "user-round", Columns::new(&[T::Detail], 8)).in_area("people").in_section("Recruiting").under("/people/recruiting/candidates") => PeopleRecruitingCandidatesById(id) [id],
    Page::with("/people/recruiting/interviews", "Interviews and scorecards", "calendar-check", Columns::new(&[T::List], 8)).in_area("people").in_section("Recruiting") => PeopleRecruitingInterviews,
    Page::with("/people/recruiting/offers", "Offers", "handshake", Columns::new(&[T::List], 8)).in_area("people").in_section("Recruiting") => PeopleRecruitingOffers,
    // People > Pay and benefits
    Page::with("/people/payroll", "Payroll inputs and exports", "banknote", Columns::new(&[T::List], 8)).in_area("people").in_section("Pay and benefits") => PeoplePayroll,
    Page::with("/people/expenses", "Expenses and cards", "credit-card", Columns::new(&[T::List], 9)).in_area("people").in_section("Pay and benefits") => PeopleExpenses,
    Page::with("/people/benefits", "Benefits and pension", "heart-handshake", Columns::new(&[T::List], 9)).in_area("people").in_section("Pay and benefits") => PeopleBenefits,
    Page::with("/people/equity", "Equity grants and vesting", "chart-pie", Columns::new(&[T::List], 9)).in_area("people").in_section("Pay and benefits") => PeopleEquity,
    Page::with("/people/policies", "Policies", "scroll-text", Columns::new(&[T::Doc], 8)).in_area("people").in_section("Pay and benefits") => PeoplePolicies,
    Page::with("/people/settings", "HR settings", "settings", Columns::new(&[T::Form], 8)).in_area("people").in_section("Pay and benefits") => PeopleSettings,
    // People > HR records
    // People > HR records (OQ34): HR roles only (see `Page::hr_only`). `contact` is not used by any other row, so it
    // does not repeat Company > Employees' `id-card`.
    Page::with("/people/employee-records", "Employee records", "contact", Columns::new(&[T::List], 8)).in_area("people").in_section("HR records") => PeopleEmployeeRecords,
    Page::with("/people/employee-records/:employee", "Employee record", "contact", Columns::new(&[T::Detail], 8)).in_area("people").in_section("HR records").under("/people/employee-records") => PeopleEmployeeRecordsByEmployee(employee) [employee],
    // Finance > Overview
    Page::with("/finance", "Finance dashboard", "layout-dashboard", Columns::new(&[T::Dash], 10)).in_area("finance").in_section("Overview") => Finance,
    // Finance > Ledger
    Page::with("/finance/ledger/accounts", "Chart of accounts", "book-marked", Columns::new(&[T::Tree], 10)).in_area("finance").in_section("Ledger") => FinanceLedgerAccounts,
    Page::with("/finance/ledger/journals", "Journals", "notebook", Columns::new(&[T::List], 10)).in_area("finance").in_section("Ledger") => FinanceLedgerJournals,
    Page::with("/finance/ledger/entries", "Journal entries", "list", Columns::new(&[T::List], 10)).in_area("finance").in_section("Ledger") => FinanceLedgerEntries,
    Page::with("/finance/ledger/entries/:id", "Journal entry", "receipt-text", Columns::new(&[T::Detail], 10)).in_area("finance").in_section("Ledger").under("/finance/ledger/entries") => FinanceLedgerEntriesById(id) [id],
    // Finance > Banking
    Page::with("/finance/banking/accounts", "Bank accounts and feeds", "landmark", Columns::new(&[T::List], 10)).in_area("finance").in_section("Banking") => FinanceBankingAccounts,
    Page::with("/finance/banking/reconcile", "Reconciliation", "scale", Columns::new(&[T::Split], 10)).in_area("finance").in_section("Banking") => FinanceBankingReconcile,
    // Finance > Receivables
    Page::with("/finance/receivables/customers", "Customers", "users", Columns::new(&[T::List], 10)).in_area("finance").in_section("Receivables") => FinanceReceivablesCustomers,
    Page::with("/finance/receivables/quotes", "Quotes", "file-pen", Columns::new(&[T::List], 10)).in_area("finance").in_section("Receivables") => FinanceReceivablesQuotes,
    Page::with("/finance/receivables/invoices", "Invoices", "file-spreadsheet", Columns::new(&[T::List], 10)).in_area("finance").in_section("Receivables") => FinanceReceivablesInvoices,
    Page::with("/finance/receivables/invoices/:id", "Invoice", "file-check", Columns::new(&[T::Detail], 10)).in_area("finance").in_section("Receivables").under("/finance/receivables/invoices") => FinanceReceivablesInvoicesById(id) [id],
    Page::with("/finance/receivables/payments", "Payments and credit notes", "hand-coins", Columns::new(&[T::List], 10)).in_area("finance").in_section("Receivables") => FinanceReceivablesPayments,
    // Finance > Payables
    Page::with("/finance/payables/vendors", "Vendors", "truck", Columns::new(&[T::List], 10)).in_area("finance").in_section("Payables") => FinancePayablesVendors,
    Page::with("/finance/payables/requests", "Purchase requests", "shopping-cart", Columns::new(&[T::List], 10)).in_area("finance").in_section("Payables") => FinancePayablesRequests,
    Page::with("/finance/payables/orders", "Purchase orders", "package-check", Columns::new(&[T::List], 10)).in_area("finance").in_section("Payables") => FinancePayablesOrders,
    Page::with("/finance/payables/bills", "Bills", "receipt", Columns::new(&[T::List], 10)).in_area("finance").in_section("Payables") => FinancePayablesBills,
    Page::with("/finance/payables/bills/:id", "Bill", "receipt-text", Columns::new(&[T::Detail], 10)).in_area("finance").in_section("Payables").under("/finance/payables/bills") => FinancePayablesBillsById(id) [id],
    Page::with("/finance/payables/payment-runs", "Payment runs", "send", Columns::new(&[T::List], 10)).in_area("finance").in_section("Payables") => FinancePayablesPaymentRuns,
    // Finance > Planning
    Page::with("/finance/budgets", "Budgets and forecasts", "wallet", Columns::new(&[T::Grid], 10)).in_area("finance").in_section("Planning") => FinanceBudgets,
    Page::with("/finance/cost-centres", "Cost centres", "pie-chart", Columns::new(&[T::List], 10)).in_area("finance").in_section("Planning") => FinanceCostCentres,
    Page::with("/finance/assets", "Fixed assets and depreciation", "warehouse", Columns::new(&[T::List], 10)).in_area("finance").in_section("Planning") => FinanceAssets,
    // Finance > Revenue
    Page::with("/finance/revenue/sources", "Platform sources", "plug", Columns::new(&[T::List], 10)).in_area("finance").in_section("Revenue") => FinanceRevenueSources,
    Page::with("/finance/revenue/statements", "Sales statements", "file-chart-column", Columns::new(&[T::List], 10)).in_area("finance").in_section("Revenue") => FinanceRevenueStatements,
    Page::with("/finance/revenue/royalties", "Royalties and revenue share", "percent", Columns::new(&[T::List], 10)).in_area("finance").in_section("Revenue") => FinanceRevenueRoyalties,
    // Finance > Tax and reporting
    Page::with("/finance/tax", "VAT returns and tax codes", "receipt-text", Columns::new(&[T::List], 10)).in_area("finance").in_section("Tax and reporting") => FinanceTax,
    Page::with("/finance/reports", "Financial reports", "file-chart-line", Columns::new(&[T::Dash], 10)).in_area("finance").in_section("Tax and reporting") => FinanceReports,
    Page::with("/finance/close", "Period close", "lock", Columns::new(&[T::List], 10)).in_area("finance").in_section("Tax and reporting") => FinanceClose,
    // Finance > Settings
    Page::with("/finance/settings", "Finance settings", "settings", Columns::new(&[T::Form], 10)).in_area("finance").in_section("Settings") => FinanceSettings,
    // Customers > Helpdesk
    Page::with("/customers/helpdesk", "Helpdesk tickets", "headset", Columns::new(&[T::Split], 11)).in_area("customers").in_section("Helpdesk") => CustomersHelpdesk,
    Page::with("/customers/helpdesk/tickets/:id", "Ticket", "ticket", Columns::new(&[T::Chat, T::Detail], 11)).in_area("customers").in_section("Helpdesk").under("/customers/helpdesk") => CustomersHelpdeskTicketsById(id) [id],
    Page::with("/customers/helpdesk/macros", "Macros", "zap", Columns::new(&[T::List], 11)).in_area("customers").in_section("Helpdesk") => CustomersHelpdeskMacros,
    Page::with("/customers/helpdesk/slas", "SLAs", "timer", Columns::new(&[T::List], 11)).in_area("customers").in_section("Helpdesk") => CustomersHelpdeskSlas,
    Page::with("/customers/helpdesk/reports", "Helpdesk reports", "chart-column", Columns::new(&[T::Dash], 11)).in_area("customers").in_section("Helpdesk") => CustomersHelpdeskReports,
    // Customers > Players
    Page::with("/customers/players", "Players", "gamepad-2", Columns::new(&[T::List], 11)).in_area("customers").in_section("Players") => CustomersPlayers,
    Page::with("/customers/players/:id", "Player", "user-round", Columns::new(&[T::Detail], 11)).in_area("customers").in_section("Players").under("/customers/players") => CustomersPlayersById(id) [id],
    // Customers > Sales
    Page::with("/customers/contacts", "Contacts", "contact", Columns::new(&[T::List], 11)).in_area("customers").in_section("Sales") => CustomersContacts,
    Page::with("/customers/companies", "Companies", "building", Columns::new(&[T::List], 11)).in_area("customers").in_section("Sales") => CustomersCompanies,
    Page::with("/customers/pipeline", "Sales pipeline", "funnel", Columns::new(&[T::Board], 11)).in_area("customers").in_section("Sales") => CustomersPipeline,
    Page::with("/customers/contracts", "Contracts and subscriptions", "file-pen-line", Columns::new(&[T::List], 11)).in_area("customers").in_section("Sales") => CustomersContracts,
    // Customers > Moderation
    Page::with("/customers/moderation/queue", "Moderation queue", "list-checks", Columns::new(&[T::Split], 11)).in_area("customers").in_section("Moderation") => CustomersModerationQueue,
    Page::with("/customers/moderation/reports", "Player reports", "flag", Columns::new(&[T::List], 11)).in_area("customers").in_section("Moderation") => CustomersModerationReports,
    Page::with("/customers/moderation/sanctions", "Sanctions", "ban", Columns::new(&[T::List], 11)).in_area("customers").in_section("Moderation") => CustomersModerationSanctions,
    Page::with("/customers/moderation/announcements", "Community announcements", "megaphone", Columns::new(&[T::List], 11)).in_area("customers").in_section("Moderation") => CustomersModerationAnnouncements,
    // Customers > Settings
    Page::with("/customers/settings", "Customer settings", "settings", Columns::new(&[T::Form], 11)).in_area("customers").in_section("Settings") => CustomersSettings,
    // Operations > Service desk
    Page::with("/ops/service-desk", "Service desk", "concierge-bell", Columns::new(&[T::Split], 9)).in_area("operations").in_section("Service desk") => OpsServiceDesk,
    Page::with("/ops/service-desk/catalogue", "Request catalogue", "list", Columns::new(&[T::List], 9)).in_area("operations").in_section("Service desk") => OpsServiceDeskCatalogue,
    // Operations > Inventory
    Page::with("/ops/inventory/items", "Items", "package", Columns::new(&[T::List], 9)).in_area("operations").in_section("Inventory") => OpsInventoryItems,
    Page::with("/ops/inventory/items/:id", "Item", "box", Columns::new(&[T::Detail], 9)).in_area("operations").in_section("Inventory").under("/ops/inventory/items") => OpsInventoryItemsById(id) [id],
    Page::with("/ops/inventory/stock", "Stock levels", "layers", Columns::new(&[T::List], 9)).in_area("operations").in_section("Inventory") => OpsInventoryStock,
    Page::with("/ops/inventory/locations", "Warehouses and locations", "map-pin", Columns::new(&[T::Tree], 9)).in_area("operations").in_section("Inventory") => OpsInventoryLocations,
    Page::with("/ops/inventory/moves", "Stock moves", "arrow-left-right", Columns::new(&[T::List], 9)).in_area("operations").in_section("Inventory") => OpsInventoryMoves,
    Page::with("/ops/inventory/stocktakes", "Stocktakes", "clipboard-list", Columns::new(&[T::List], 9)).in_area("operations").in_section("Inventory") => OpsInventoryStocktakes,
    // Operations > Devices and access
    Page::with("/ops/devices", "Devices", "laptop", Columns::new(&[T::List], 9)).in_area("operations").in_section("Devices and access") => OpsDevices,
    Page::with("/ops/devices/:id", "Device", "smartphone", Columns::new(&[T::Detail], 9)).in_area("operations").in_section("Devices and access").under("/ops/devices") => OpsDevicesById(id) [id],
    Page::with("/ops/software", "Software and licences", "app-window", Columns::new(&[T::List], 9)).in_area("operations").in_section("Devices and access") => OpsSoftware,
    Page::with("/ops/access", "App access and provisioning rules", "key-round", Columns::new(&[T::List], 9)).in_area("operations").in_section("Devices and access") => OpsAccess,
    Page::with("/ops/access/requests", "Access requests", "user-check", Columns::new(&[T::List], 9)).in_area("operations").in_section("Devices and access") => OpsAccessRequests,
    // Operations > Approvals and automation
    Page::with("/ops/approvals", "Approvals and requests", "stamp", Columns::new(&[T::List], 8)).in_area("operations").in_section("Approvals and automation") => OpsApprovals,
    Page::with("/ops/automations", "Automation rules", "workflow", Columns::new(&[T::List], 9)).in_area("operations").in_section("Approvals and automation") => OpsAutomations,
    Page::with("/ops/automations/runs", "Run history", "rotate-ccw-clock", Columns::new(&[T::List], 9)).in_area("operations").in_section("Approvals and automation") => OpsAutomationsRuns,
    Page::with("/ops/automations/webhooks", "Webhooks", "webhook", Columns::new(&[T::List], 9)).in_area("operations").in_section("Approvals and automation") => OpsAutomationsWebhooks,
    // Analytics > Dashboards and reports
    Page::with("/analytics", "Dashboards", "layout-dashboard", Columns::new(&[T::List], 12)).in_area("analytics").in_section("Dashboards and reports") => Analytics,
    Page::with("/analytics/d/:id", "Dashboard", "layout-panel-top", Columns::new(&[T::Dash], 12)).in_area("analytics").in_section("Dashboards and reports").under("/analytics") => AnalyticsDById(id) [id],
    Page::with("/analytics/reports", "Reports", "file-chart-column", Columns::new(&[T::List], 12)).in_area("analytics").in_section("Dashboards and reports") => AnalyticsReports,
    Page::with("/analytics/reports/:id", "Report", "file-chart-line", Columns::new(&[T::Dash], 12)).in_area("analytics").in_section("Dashboards and reports").under("/analytics/reports") => AnalyticsReportsById(id) [id],
    // Analytics > Data
    Page::with("/analytics/sources", "Data sources", "database", Columns::new(&[T::List], 12)).in_area("analytics").in_section("Data") => AnalyticsSources,
    // Admin > Organisation
    Page::with("/admin/organisation", "Organisation", "building-complex", Columns::new(&[T::Form], 1)).in_area("admin").in_section("Organisation") => AdminOrganisation,
    Page::with("/admin/users", "Users and guests", "user-cog", Columns::new(&[T::List], 1)).in_area("admin").in_section("Organisation") => AdminUsers,
    Page::with("/admin/roles", "Roles and permission matrix", "shield-check", Columns::new(&[T::Grid], 1)).in_area("admin").in_section("Organisation") => AdminRoles,
    Page::with("/admin/policies", "Access policies and policy tester", "scale", Columns::new(&[T::List], 1)).in_area("admin").in_section("Organisation") => AdminPolicies,
    Page::with("/admin/localisation", "Languages, formats and holidays", "languages", Columns::new(&[T::Form], 1)).in_area("admin").in_section("Organisation") => AdminLocalisation,
    // Admin > Security and audit
    Page::with("/admin/security", "Sign-in, sessions and 2FA", "lock", Columns::new(&[T::Form], 13)).in_area("admin").in_section("Security and audit") => AdminSecurity,
    Page::with("/admin/audit", "Audit log", "scroll-text", Columns::new(&[T::List], 1)).in_area("admin").in_section("Security and audit") => AdminAudit,
    Page::with("/admin/compliance", "Retention, exports and data requests", "file-check", Columns::new(&[T::List], 13)).in_area("admin").in_section("Security and audit") => AdminCompliance,
    // Admin > Integrations
    Page::with("/admin/integrations", "Integrations", "plug-zap", Columns::new(&[T::List], 7)).in_area("admin").in_section("Integrations") => AdminIntegrations,
    Page::with("/admin/mail", "Mail domains and routing", "mail", Columns::new(&[T::List], 4)).in_area("admin").in_section("Integrations") => AdminMail,
    Page::with("/admin/chat", "Chat channels, guests and retention", "message-square", Columns::new(&[T::List], 3)).in_area("admin").in_section("Integrations") => AdminChat,
    // Admin > Projects
    Page::with("/admin/types-tags", "Types & Tags", "tag", Columns::new(&[T::Form], 1)).in_area("admin").in_section("Projects") => AdminTypesTags,
    // Admin > Content
    // Admin > Content (CMS.6): the content types (collections). The organisation's files are Company > Information > Assets.
    Page::with("/admin/content/page-types", "Page types", "layers", Columns::new(&[T::List], 9)).in_area("admin").in_section("Content") => AdminContentPageTypes,
    Page::with("/admin/content/asset-tags", "Asset tags", "tag", Columns::new(&[T::Form], 1)).in_area("admin").in_section("Content") => AdminContentAssetTags,
    Page::with("/admin/content/asset-roles", "Asset roles", "shield-check", Columns::new(&[T::Grid], 1)).in_area("admin").in_section("Content") => AdminContentAssetRoles,
    Page::with("/admin/content/asset-access", "Asset access", "user-check", Columns::new(&[T::List], 1)).in_area("admin").in_section("Content") => AdminContentAssetAccess,
    // Admin > System
    Page::with("/admin/api", "API tokens and share links", "key-round", Columns::new(&[T::List], 1)).in_area("admin").in_section("System") => AdminApi,
    Page::with("/admin/system", "System health", "activity", Columns::new(&[T::Dash], 1)).in_area("admin").in_section("System") => AdminSystem,
}
