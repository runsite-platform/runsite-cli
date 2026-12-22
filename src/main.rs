mod api;
mod cli;
mod commands;
mod config;
mod error;
mod output;
mod tui;
mod update;

/// Sent with every HTTP request: the platform API and GitHub releases.
pub const USER_AGENT: &str = concat!("runsite-cli/", env!("CARGO_PKG_VERSION"));

use anyhow::Result;
use api::{DatabaseCommand, ServiceCommand, StorageKeyPermissions};
use clap::Parser;
use cli::{
    BillingCommands, BucketCommands, BucketKeyCommands, Cli, Commands, ContextCommands, DbCommands,
    DeploymentCommands, DiskCommands, EmailCommands, EnvCommands, LimitCommands, OutputFormat,
    ProjectCommands, ServiceCommands,
};
use output::emit;
use std::io;

/// Rust masks SIGPIPE at startup, so writing to a closed pipe raises an IO
/// error that `println!` turns into a panic. Restoring the default handler
/// makes `runsite service list | head` exit quietly like every other CLI.
#[cfg(unix)]
fn restore_default_sigpipe() {
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

#[cfg(not(unix))]
fn restore_default_sigpipe() {}

#[tokio::main]
async fn main() {
    restore_default_sigpipe();
    let cli = Cli::parse();
    let notifier = if wants_update_notice(&cli) {
        update::notice::UpdateNotifier::start()
    } else {
        update::notice::UpdateNotifier::disabled()
    };
    let result = run(cli).await;
    notifier.finish().await;
    if let Err(err) = result {
        if let Some(commands::shell::RemoteExit(code)) = err.downcast_ref() {
            std::process::exit(*code);
        }
        eprintln!("{}: {}", "error".red(), err);
        std::process::exit(1);
    }
}

/// The folder's `runsite link`, if any. A broken link file is reported, not
/// fatal, so commands that name their service still work.
fn linked_service(folder: &std::path::Path) -> Option<config::link::FoundLink> {
    match config::link::find_link(folder) {
        Ok(found) => found,
        Err(error) => {
            eprintln!("{}: {error}; ignoring it", "warning".yellow());
            None
        }
    }
}

/// Where streamed logs go: stdout, unless stdout carries a JSON report.
fn log_writer(format: OutputFormat) -> Box<dyn io::Write> {
    match format {
        OutputFormat::Text => Box::new(io::stdout()),
        OutputFormat::Json => Box::new(io::stderr()),
    }
}

fn wants_update_notice(cli: &Cli) -> bool {
    let quiet_command = matches!(
        cli.command,
        Some(Commands::Upgrade { .. } | Commands::Completions { .. })
    );
    !quiet_command && update::notice::should_check(matches!(cli.output, OutputFormat::Json))
}

use colored::Colorize;

async fn run(cli: Cli) -> Result<()> {
    // Decided before the config is read, so a broken config never changes
    // what a bare `runsite` does outside a terminal.
    if cli.command.is_none() && (!tui::is_interactive() || matches!(cli.output, OutputFormat::Json))
    {
        use clap::CommandFactory;
        eprint!("{}", Cli::command().render_help());
        std::process::exit(2);
    }

    // Needs no config, so a broken config.toml can still be fixed by upgrading.
    if let Some(Commands::Upgrade { check }) = cli.command {
        return output::emit(cli.output, &update::install::upgrade(check).await?);
    }

    let config_file = config::ConfigFile::locate()?;
    let profile = config_file.load_profile(cli.profile.as_deref())?;
    let working_folder = std::env::current_dir()?;
    let link = linked_service(&working_folder);
    let client = api::ApiClient::new(profile.clone())
        .with_linked_service(link.as_ref().map(|found| found.link.service_id));
    let format = cli.output;

    let Some(command) = cli.command else {
        return tui::run(profile, config_file).await;
    };

    match command {
        Commands::Ui => {
            if !tui::is_interactive() {
                anyhow::bail!("`runsite ui` needs an interactive terminal");
            }
            tui::run(profile, config_file).await?;
        }

        Commands::Login { token } => emit(
            format,
            &commands::auth::login(&client, &profile, token.as_deref()).await?,
        )?,

        Commands::Logout => emit(format, &commands::auth::logout(&profile)?)?,

        Commands::Whoami => emit(format, &commands::auth::whoami(&client).await?)?,

        Commands::Service(sub) => match sub {
            ServiceCommands::List { all } => {
                emit(format, &commands::service::list(&client, all).await?)?
            }
            ServiceCommands::Create(args) => {
                emit(format, &commands::service::create(&client, &args).await?)?
            }
            ServiceCommands::Status { service } => emit(
                format,
                &commands::service::status(&client, service.as_deref()).await?,
            )?,
            ServiceCommands::Start { service } => emit(
                format,
                &commands::service::run_command(&client, service.as_deref(), ServiceCommand::Start)
                    .await?,
            )?,
            ServiceCommands::Stop { service } => emit(
                format,
                &commands::service::run_command(&client, service.as_deref(), ServiceCommand::Stop)
                    .await?,
            )?,
            ServiceCommands::Restart { service } => emit(
                format,
                &commands::service::run_command(
                    &client,
                    service.as_deref(),
                    ServiceCommand::Restart,
                )
                .await?,
            )?,
            ServiceCommands::Delete { service, yes } => emit(
                format,
                &commands::service::delete(&client, &service, yes).await?,
            )?,
        },

        Commands::Deploy {
            service,
            watch: false,
        } => emit(
            format,
            &commands::deploy::trigger(&client, service.as_deref()).await?,
        )?,

        Commands::Deploy {
            service,
            watch: true,
        } => {
            let finished = commands::deploy::trigger_and_watch(
                &client,
                service.as_deref(),
                &mut *log_writer(format),
                &commands::deploy::WatchTiming::default(),
            )
            .await?;
            emit(format, &finished)?;
            finished.ensure_live()?;
        }

        Commands::Deployments(sub) => match sub {
            DeploymentCommands::List { service, limit } => emit(
                format,
                &commands::deployments::list(&client, service.as_deref(), limit).await?,
            )?,
            DeploymentCommands::Rollback {
                deployment,
                service,
            } => emit(
                format,
                &commands::deployments::rollback(&client, service.as_deref(), &deployment).await?,
            )?,
        },

        Commands::Link { service } => emit(
            format,
            &commands::link::link(&client, service.as_deref(), &working_folder).await?,
        )?,

        Commands::Unlink => emit(format, &commands::link::unlink(&working_folder)?)?,

        Commands::Status { all } => {
            let overview = commands::status::overview(&client, all).await?;
            emit(format, &overview)?;
            overview.ensure_healthy()?;
        }

        Commands::Logs {
            service,
            tail,
            follow: false,
        } => emit(
            format,
            &commands::logs::tail(&client, service.as_deref(), tail).await?,
        )?,

        Commands::Logs {
            service,
            tail,
            follow: true,
        } => {
            if matches!(format, OutputFormat::Json) {
                anyhow::bail!("`runsite logs --follow` prints plain lines; drop `--output json`");
            }
            commands::logs::follow(&client, service.as_deref(), tail, &mut io::stdout().lock())
                .await?;
        }

        Commands::Metrics { service, period } => emit(
            format,
            &commands::metrics::show(&client, service.as_deref(), period).await?,
        )?,

        Commands::Shell { service } => {
            commands::shell::interactive(&client, service.as_deref()).await?
        }

        Commands::Run { service, command } => {
            commands::shell::run(&client, service.as_deref(), &command).await?
        }

        Commands::Env(sub) => match sub {
            EnvCommands::List { service } => emit(
                format,
                &commands::env::list(&client, service.as_deref()).await?,
            )?,
            EnvCommands::Set {
                service,
                vars,
                from_file,
            } => emit(
                format,
                &commands::env::set(&client, service.as_deref(), &vars, from_file.as_deref())
                    .await?,
            )?,
            EnvCommands::Delete { service, keys } => emit(
                format,
                &commands::env::delete(&client, service.as_deref(), &keys).await?,
            )?,
        },

        Commands::Project(sub) => match sub {
            ProjectCommands::List => emit(format, &commands::project::list(&client).await?)?,
            ProjectCommands::Create { name, description } => emit(
                format,
                &commands::project::create(&client, &name, description).await?,
            )?,
            ProjectCommands::Use { project } => emit(
                format,
                &commands::project::use_project(&client, &profile, &project).await?,
            )?,
            ProjectCommands::Unset => emit(format, &commands::project::unset_project(&profile)?)?,
        },

        Commands::Db(sub) => match sub {
            DbCommands::List { all } => {
                emit(format, &commands::database::list(&client, all).await?)?
            }
            DbCommands::Create {
                name,
                plan,
                engine,
                project,
            } => emit(
                format,
                &commands::database::create(&client, &name, &plan, engine, project.as_deref())
                    .await?,
            )?,
            DbCommands::Status { database } => emit(
                format,
                &commands::database::status(&client, &database).await?,
            )?,
            DbCommands::Start { database } => emit(
                format,
                &commands::database::change_state(&client, &database, DatabaseCommand::Start)
                    .await?,
            )?,
            DbCommands::Stop { database } => emit(
                format,
                &commands::database::change_state(&client, &database, DatabaseCommand::Stop)
                    .await?,
            )?,
            DbCommands::Delete { database, yes } => emit(
                format,
                &commands::database::delete(&client, &database, yes).await?,
            )?,
            DbCommands::Connect { database, service } => emit(
                format,
                &commands::database::connect(&client, &database, service.as_deref()).await?,
            )?,
        },

        Commands::Bucket(sub) => match sub {
            BucketCommands::List => emit(format, &commands::bucket::list(&client).await?)?,
            BucketCommands::Status { name } => {
                emit(format, &commands::bucket::status(&client, &name).await?)?
            }
            BucketCommands::Create { name, public } => emit(
                format,
                &commands::bucket::create(&client, &name, public).await?,
            )?,
            BucketCommands::Update { name, public, .. } => emit(
                format,
                &commands::bucket::update(&client, &name, public).await?,
            )?,
            BucketCommands::Delete { name, yes } => emit(
                format,
                &commands::bucket::delete(&client, &name, yes).await?,
            )?,
            BucketCommands::Connect { name, service } => emit(
                format,
                &commands::bucket::connect(&client, &name, service.as_deref()).await?,
            )?,
            BucketCommands::Keys(BucketKeyCommands::List { bucket }) => emit(
                format,
                &commands::bucket::list_keys(&client, bucket.as_deref()).await?,
            )?,
            BucketCommands::Keys(BucketKeyCommands::Create {
                bucket,
                name,
                read_only,
                allow_delete,
            }) => emit(
                format,
                &commands::bucket::create_key(
                    &client,
                    &bucket,
                    name,
                    StorageKeyPermissions {
                        read: true,
                        write: !read_only,
                        delete: allow_delete,
                    },
                )
                .await?,
            )?,
            BucketCommands::Keys(BucketKeyCommands::Delete { key_id, yes }) => emit(
                format,
                &commands::bucket::delete_key(&client, key_id, yes).await?,
            )?,
        },

        Commands::Email(sub) => match sub {
            EmailCommands::List => emit(format, &commands::email::list(&client).await?)?,
            EmailCommands::Status { email_service } => emit(
                format,
                &commands::email::status(&client, &email_service).await?,
            )?,
            EmailCommands::Domains { email_service } => emit(
                format,
                &commands::email::domains(&client, &email_service).await?,
            )?,
            EmailCommands::Verify {
                email_service,
                domain,
            } => emit(
                format,
                &commands::email::verify(&client, &email_service, &domain).await?,
            )?,
            EmailCommands::Stats { email_service } => emit(
                format,
                &commands::email::stats(&client, &email_service).await?,
            )?,
            EmailCommands::Connect {
                email_service,
                service,
            } => emit(
                format,
                &commands::email::connect(&client, &email_service, service.as_deref()).await?,
            )?,
        },

        Commands::Disk { service, command } => {
            let service = service.as_deref();
            let settings = commands::disk::TransferSettings::default();
            match command {
                DiskCommands::Ls { path } => emit(
                    format,
                    &commands::disk::list(&client, service, &path).await?,
                )?,
                DiskCommands::Download {
                    remote,
                    local,
                    force,
                } => emit(
                    format,
                    &commands::disk::download(
                        &client,
                        service,
                        &remote,
                        local.as_deref(),
                        force,
                        &settings,
                    )
                    .await?,
                )?,
                DiskCommands::Upload { local, remote } => emit(
                    format,
                    &commands::disk::upload(&client, service, &local, &remote, &settings).await?,
                )?,
                DiskCommands::Mkdir { path } => emit(
                    format,
                    &commands::disk::create_directory(&client, service, &path).await?,
                )?,
                DiskCommands::Mv { from, to } => emit(
                    format,
                    &commands::disk::move_file(&client, service, &from, &to).await?,
                )?,
                DiskCommands::Rm {
                    path,
                    recursive,
                    yes,
                } => emit(
                    format,
                    &commands::disk::delete(&client, service, &path, recursive, yes).await?,
                )?,
            }
        }

        Commands::Plans { service_type } => emit(
            format,
            &commands::database::plans(&client, service_type).await?,
        )?,

        Commands::Billing(sub) => match sub {
            BillingCommands::Balance => emit(format, &commands::billing::balance(&client).await?)?,
            BillingCommands::Usage => emit(format, &commands::billing::usage(&client).await?)?,
            BillingCommands::Invoices {
                download: Some(month),
                file,
                ..
            } => emit(
                format,
                &commands::billing::download_statement(&client, &month, file.as_deref()).await?,
            )?,
            BillingCommands::Invoices { limit, .. } => {
                emit(format, &commands::billing::invoices(&client, limit).await?)?
            }
            BillingCommands::Limit { command: None } => {
                emit(format, &commands::billing::show_limit(&client).await?)?
            }
            BillingCommands::Limit {
                command: Some(LimitCommands::Set { amount_cents, yes }),
            } => emit(
                format,
                &commands::billing::change_limit(&client, Some(amount_cents), yes).await?,
            )?,
            BillingCommands::Limit {
                command: Some(LimitCommands::Disable { yes }),
            } => emit(
                format,
                &commands::billing::change_limit(&client, None, yes).await?,
            )?,
        },

        Commands::Context(sub) => match sub {
            ContextCommands::Show => emit(
                format,
                &commands::context::show(&client, &profile, link.as_ref()).await?,
            )?,
            ContextCommands::SetUrl { url } => {
                emit(format, &commands::context::set_url(&profile, &url)?)?
            }
        },

        Commands::Upgrade { .. } => unreachable!("handled before the config is loaded"),

        Commands::Completions { shell } => {
            use clap::CommandFactory;
            clap_complete::generate(
                shell,
                &mut Cli::command(),
                "runsite",
                &mut std::io::stdout(),
            );
        }
    }

    Ok(())
}
