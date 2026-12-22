use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "runsite",
    about = "Runsite CLI — deploy and manage your services",
    version,
    propagate_version = true
)]
pub struct Cli {
    /// Without a subcommand, an interactive terminal opens the TUI
    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Output format
    #[arg(long, global = true, default_value = "text")]
    pub output: OutputFormat,

    /// Config profile to use
    #[arg(long, global = true, env = "RUNSITE_PROFILE")]
    pub profile: Option<String>,
}

#[derive(ValueEnum, Clone, Copy, Default)]
pub enum OutputFormat {
    #[default]
    Text,
    Json,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Open the interactive terminal UI
    Ui,

    /// Authenticate with Runsite
    Login {
        /// Use an API key from the dashboard instead of email + password
        #[arg(long)]
        token: Option<String>,
    },

    /// Clear saved credentials
    Logout,

    /// Show currently authenticated user
    Whoami,

    /// Manage web services
    #[command(subcommand)]
    Service(ServiceCommands),

    /// Trigger a new deployment
    Deploy {
        /// Service name or ID
        service: Option<String>,

        /// Follow the build logs and wait until the deployment finishes; exit non-zero unless it goes live
        #[arg(long, short)]
        watch: bool,
    },

    /// List deployments and roll back
    #[command(subcommand, visible_alias = "deployment")]
    Deployments(DeploymentCommands),

    /// Link this folder to a service, so commands run here act on it when none is named
    Link {
        /// Service name or ID
        service: Option<String>,
    },

    /// Remove the folder's link to a service
    Unlink,

    /// Show every service and database in the current project; exit non-zero if any failed
    Status {
        /// Include services and databases from every project
        #[arg(long)]
        all: bool,
    },

    /// Show recent logs from a service
    Logs {
        /// Service name or ID
        service: Option<String>,

        /// Number of recent log lines to show (at most 2000 with --follow)
        #[arg(long, short, default_value = "100", value_parser = clap::value_parser!(u32).range(1..=10000))]
        tail: u32,

        /// Keep printing new log lines until interrupted
        #[arg(long, short)]
        follow: bool,
    },

    /// Show CPU, memory and instance count of a service, and their trend
    Metrics {
        /// Service name or ID
        service: Option<String>,

        /// Window for the trend: 90s, 30m, 1h, 7d (1 minute to 7 days)
        #[arg(long, default_value = "1h", value_parser = crate::commands::metrics::parse_period)]
        period: u32,
    },

    /// Open an interactive shell in a running instance (needs an admin-scoped API key)
    Shell {
        /// Service name or ID
        service: Option<String>,
    },

    /// Run one command in a running instance and exit with its code (needs an admin-scoped API key)
    Run {
        /// Service name or ID
        service: Option<String>,

        /// Command to run (after --)
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },

    /// Manage environment variables
    #[command(subcommand)]
    Env(EnvCommands),

    /// Manage files on a service's persistent disk; the service must be running
    Disk {
        /// Service name or ID; defaults to the linked service
        #[arg(long, short, global = true)]
        service: Option<String>,

        #[command(subcommand)]
        command: DiskCommands,
    },

    /// Manage projects
    #[command(subcommand)]
    Project(ProjectCommands),

    /// Manage Postgres and Redis databases
    #[command(subcommand)]
    Db(DbCommands),

    /// Manage object storage buckets and their S3 access keys
    #[command(subcommand)]
    Bucket(BucketCommands),

    /// Manage email services: sending domains, statistics and connections
    #[command(subcommand)]
    Email(EmailCommands),

    /// List plans with monthly prices
    Plans {
        /// Service type
        #[arg(value_enum)]
        service_type: PlanServiceType,
    },

    /// Show balance, usage and invoices, and manage the spending limit
    #[command(subcommand)]
    Billing(BillingCommands),

    /// Show or update CLI context
    #[command(subcommand)]
    Context(ContextCommands),

    /// Update runsite to the latest release
    #[command(visible_alias = "update")]
    Upgrade {
        /// Only report whether a newer version exists
        #[arg(long)]
        check: bool,
    },

    /// Generate shell completion scripts
    Completions {
        /// Shell to generate completions for
        shell: clap_complete::Shell,
    },
}

#[derive(Subcommand)]
pub enum ServiceCommands {
    /// List web services in the current project
    List {
        /// List services from every project, not just the selected one
        #[arg(long)]
        all: bool,
    },

    /// Create a web service from a git repository or a container image
    Create(Box<ServiceCreateArgs>),

    /// Show service status
    Status {
        /// Service name or ID
        service: Option<String>,
    },

    /// Start a stopped service
    Start {
        /// Service name or ID
        service: Option<String>,
    },

    /// Stop a running service
    Stop {
        /// Service name or ID
        service: Option<String>,
    },

    /// Restart a service
    Restart {
        /// Service name or ID
        service: Option<String>,
    },

    /// Delete a service with its disk and env vars (needs an admin API key)
    Delete {
        /// Service name or ID
        service: String,

        /// Skip the confirmation prompt
        #[arg(long)]
        yes: bool,
    },
}

#[derive(ValueEnum, Clone, Copy)]
pub enum ServiceType {
    Service,
    StaticSite,
    Worker,
}

impl ServiceType {
    pub fn as_api_value(self) -> &'static str {
        match self {
            ServiceType::Service => "web_service",
            ServiceType::StaticSite => "static_site",
            ServiceType::Worker => "worker",
        }
    }
}

#[derive(Args)]
#[command(group(ArgGroup::new("source").required(true).args(["repo", "image"])))]
pub struct ServiceCreateArgs {
    /// Service name
    pub name: String,

    /// Git repository URL to build from
    #[arg(long)]
    pub repo: Option<String>,

    /// Container image to run instead of building (e.g. nginx:1.27)
    #[arg(long, conflicts_with_all = ["branch", "build_command", "dockerfile", "root_dir", "auto_deploy"])]
    pub image: Option<String>,

    /// Git branch to deploy (default: main)
    #[arg(long)]
    pub branch: Option<String>,

    /// Project name or ID (default: the current project)
    #[arg(long)]
    pub project: Option<String>,

    /// Service type
    #[arg(long = "type", value_enum)]
    pub service_type: Option<ServiceType>,

    /// Port the app listens on (default: 8080)
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    pub port: Option<u16>,

    /// Build command
    #[arg(long)]
    pub build_command: Option<String>,

    /// Start command
    #[arg(long)]
    pub start_command: Option<String>,

    /// Path to the Dockerfile inside the repository
    #[arg(long)]
    pub dockerfile: Option<String>,

    /// Subdirectory of the repository to build from
    #[arg(long)]
    pub root_dir: Option<String>,

    /// Minimum number of instances (1-5)
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=5))]
    pub min_instances: Option<u8>,

    /// Maximum number of instances (1-5)
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=5))]
    pub max_instances: Option<u8>,

    /// Redeploy automatically on every push to the branch
    #[arg(long)]
    pub auto_deploy: bool,

    /// Environment variable in KEY=VALUE format, stored as a secret (repeatable)
    #[arg(long = "env", value_name = "KEY=VALUE")]
    pub env_vars: Vec<String>,
}

#[derive(Subcommand)]
pub enum DeploymentCommands {
    /// List recent deployments of a service
    List {
        /// Service name or ID
        service: Option<String>,

        /// Number of deployments to show (1-100)
        #[arg(long, short, default_value = "10", value_parser = clap::value_parser!(u8).range(1..=100))]
        limit: u8,
    },

    /// Roll a service back to a previous deployment
    Rollback {
        /// Deployment ID or its short prefix from `deployments list`
        deployment: String,

        /// Service name or ID
        service: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum EnvCommands {
    /// List environment variables for a service
    List {
        /// Service name or ID
        service: Option<String>,
    },

    /// Set one or more environment variables (KEY=VALUE ...), or every one in a .env file
    Set {
        /// Service name or ID
        service: Option<String>,

        /// Variables in KEY=VALUE format; they win over the same keys in --from-file
        #[arg(required_unless_present = "from_file")]
        vars: Vec<String>,

        /// Read variables from a .env file (KEY=VALUE lines, # comments)
        #[arg(long, value_name = "PATH")]
        from_file: Option<std::path::PathBuf>,
    },

    /// Delete one or more environment variables
    Delete {
        /// Service name or ID
        service: Option<String>,

        /// Variable names to delete
        #[arg(required = true)]
        keys: Vec<String>,
    },
}

#[derive(ValueEnum, Clone, Copy)]
pub enum DbEngine {
    Postgres,
    Redis,
}

#[derive(ValueEnum, Clone, Copy)]
pub enum PlanServiceType {
    Web,
    Postgres,
    Redis,
}

/// Disk paths start at the root of the disk, not of the container.
#[derive(Subcommand)]
pub enum DiskCommands {
    /// List a directory
    #[command(visible_alias = "list")]
    Ls {
        /// Directory on the disk
        #[arg(default_value = "/")]
        path: String,
    },

    /// Save a file from the disk to this computer
    Download {
        /// File on the disk
        remote: String,

        /// Where to save it; defaults to the file's name in the current folder
        local: Option<PathBuf>,

        /// Replace the local file if it exists
        #[arg(long, short)]
        force: bool,
    },

    /// Send a file from this computer to the disk, replacing an existing one
    Upload {
        /// File on this computer
        local: PathBuf,

        /// Path on the disk; end it with / to keep the file's name
        remote: String,
    },

    /// Create a directory
    Mkdir {
        /// Directory to create; its parent must exist
        path: String,
    },

    /// Move or rename a file or directory
    Mv {
        /// Current path on the disk
        from: String,

        /// New path on the disk; it must not exist
        to: String,
    },

    /// Delete a file or directory (needs an admin-scoped API key)
    Rm {
        /// Path on the disk
        path: String,

        /// Delete a directory with everything in it
        #[arg(long, short)]
        recursive: bool,

        /// Skip the confirmation prompt
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum DbCommands {
    /// List Postgres and Redis databases in the current project
    List {
        /// List databases from every project, not just the selected one
        #[arg(long)]
        all: bool,
    },

    /// Create a database (billed from your balance)
    Create {
        /// Database name
        name: String,

        /// Plan slug or ID (see `runsite plans postgres` / `runsite plans redis`)
        #[arg(long)]
        plan: String,

        /// Database engine
        #[arg(long, value_enum, default_value = "postgres")]
        engine: DbEngine,

        /// Project name or ID; defaults to the project selected with `runsite project use`
        #[arg(long)]
        project: Option<String>,
    },

    /// Show a database's status, plan, hostnames and current load
    Status {
        /// Database name or ID
        database: String,
    },
    /// Start a stopped database
    Start {
        /// Database name or ID
        database: String,
    },

    /// Stop a running database (data is kept)
    Stop {
        /// Database name or ID
        database: String,
    },

    /// Delete a database and all its data (needs an admin API key)
    Delete {
        /// Database name or ID
        database: String,

        /// Skip the confirmation prompt
        #[arg(long)]
        yes: bool,
    },

    /// Inject DATABASE_URL or REDIS_URL into a service of the same project
    Connect {
        /// Database name or ID
        database: String,

        /// Service name or ID
        #[arg(long)]
        service: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum BucketCommands {
    /// List every bucket in the workspace
    List,

    /// Show a bucket's access, size and object count
    Status {
        /// Bucket name
        #[arg(value_parser = crate::commands::bucket::parse_bucket_name)]
        name: String,
    },

    /// Create a bucket, private unless --public is given
    Create {
        /// Bucket name, unique across all Runsite accounts
        #[arg(value_parser = crate::commands::bucket::parse_bucket_name)]
        name: String,

        /// Let anyone download the bucket's objects without a key
        #[arg(long)]
        public: bool,
    },

    /// Make a bucket public or private
    #[command(group = ArgGroup::new("access").required(true))]
    Update {
        /// Bucket name
        #[arg(value_parser = crate::commands::bucket::parse_bucket_name)]
        name: String,

        /// Let anyone download the bucket's objects without a key
        #[arg(long, group = "access")]
        public: bool,

        /// Require a key to download the bucket's objects
        #[arg(long, group = "access")]
        private: bool,
    },

    /// Delete a bucket and every object in it (needs an admin API key)
    Delete {
        /// Bucket name
        #[arg(value_parser = crate::commands::bucket::parse_bucket_name)]
        name: String,

        /// Skip the confirmation prompt
        #[arg(long)]
        yes: bool,
    },

    /// Give a service access to a bucket: a new S3 key and the bucket's address as env vars
    Connect {
        /// Bucket name
        #[arg(value_parser = crate::commands::bucket::parse_bucket_name)]
        name: String,
        /// Service name or ID
        #[arg(long)]
        service: Option<String>,
    },
    /// Manage S3 access keys
    #[command(subcommand)]
    Keys(BucketKeyCommands),
}

#[derive(Subcommand)]
pub enum BucketKeyCommands {
    /// List S3 access keys; secrets are never shown again
    List {
        /// Only keys that work on this bucket
        #[arg(value_parser = crate::commands::bucket::parse_bucket_name)]
        bucket: Option<String>,
    },

    /// Create a key for one bucket and print its secret once
    Create {
        /// Bucket name
        #[arg(value_parser = crate::commands::bucket::parse_bucket_name)]
        bucket: String,

        /// Label shown in the dashboard
        #[arg(long)]
        name: Option<String>,

        /// Only allow reading objects
        #[arg(long, conflicts_with = "allow_delete")]
        read_only: bool,

        /// Also allow deleting objects
        #[arg(long)]
        allow_delete: bool,
    },

    /// Revoke a key (needs an admin API key)
    Delete {
        /// Key ID from `runsite bucket keys list`
        key_id: uuid::Uuid,

        /// Skip the confirmation prompt
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum EmailCommands {
    /// List every email service in the workspace
    List,

    /// Show an email service's mode, default sender and linked service
    Status {
        /// Email service name or ID
        email_service: String,
    },

    /// List sending domains and the DNS records the unverified ones need
    Domains {
        /// Email service name or ID
        email_service: String,
    },

    /// Check a sending domain's DNS records now
    Verify {
        /// Email service name or ID
        email_service: String,

        /// Domain name or ID
        domain: String,
    },

    /// Show how many emails were sent, delivered, bounced and failed
    Stats {
        /// Email service name or ID
        email_service: String,
    },

    /// Let a service send email: a sending key and the API URL as env vars
    Connect {
        /// Email service name or ID
        email_service: String,

        /// Service name or ID; it must be in a project
        #[arg(long)]
        service: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ProjectCommands {
    /// List all projects
    List,

    /// Create a project
    Create {
        /// Project name
        name: String,

        /// Project description
        #[arg(long)]
        description: Option<String>,
    },

    /// Set the current project context
    Use {
        /// Project name or ID
        project: String,
    },

    /// Clear the current project context
    Unset,
}

#[derive(Subcommand)]
pub enum BillingCommands {
    /// Show the money left, the cost per day and how long it lasts
    Balance,

    /// Show what each resource has cost this month
    Usage,

    /// List monthly invoices, or download one as PDF (needs an admin API key)
    Invoices {
        /// Number of months to list (1-36)
        #[arg(long, short, default_value = "12", value_parser = clap::value_parser!(u8).range(1..=36))]
        limit: u8,

        /// Download the statement of this month as PDF
        #[arg(long, value_name = "YYYY-MM", conflicts_with = "limit", value_parser = crate::commands::billing::parse_month)]
        download: Option<String>,

        /// Where to save the PDF (default: runsite-statement-YYYY-MM.pdf)
        #[arg(long, value_name = "PATH", requires = "download")]
        file: Option<std::path::PathBuf>,
    },

    /// Show the monthly spending limit, or change it
    Limit {
        #[command(subcommand)]
        command: Option<LimitCommands>,
    },
}

#[derive(Subcommand)]
pub enum LimitCommands {
    /// Set the monthly limit in euros (needs an admin API key)
    Set {
        /// Amount in euros, such as 50 or 12.50
        #[arg(value_name = "EUR", value_parser = crate::commands::billing::parse_euros)]
        amount_cents: i64,

        /// Skip the confirmation prompt
        #[arg(long)]
        yes: bool,
    },

    /// Turn the limit off (needs an admin API key)
    Disable {
        /// Skip the confirmation prompt
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum ContextCommands {
    /// Show current context (API URL, project, user)
    Show,

    /// Set the API server URL
    SetUrl {
        /// API URL (e.g. https://api.runsite.app)
        url: String,
    },
}
