//! Large Wet Dog - A discord bot that fixes some embed fails.
//!
//! Licensed under the Aferro GNU Public License version 3.0 or later.
//!
//! <https://www.gnu.org/licenses/agpl-3.0.html>
//!
//! <https://github.com/Scripter17/large-wet-dog>

use std::sync::Arc;

use clap::Parser;
use thiserror::Error;
use futures_util::StreamExt;
use sqlx::{Row, ConnectOptions};
use serenity::all::*;

mod get_urls;
mod gen_reply;

use gen_reply::ReplyMode;

/// The lines of help text.
const HELP_LINES: &[&str] = &[
    const_str::format!("Large Wet Dog - v{}", env!("CARGO_PKG_VERSION")),
    "A discord bot that fixes some embed fails",
    "Licensed under the Affero General Public License V3 or later",
    "https://www.gnu.org/licenses/agpl-3.0.html",
    env!("CARGO_PKG_REPOSITORY"),
    "Uses the LWD_TOKEN environment variable to log in",
];

/// The args.
#[derive(Debug, Parser)]
#[command(about = HELP_LINES[0], long_about = const_str::join!(HELP_LINES, "\n\n"))]
pub struct Args {
    /// Where to store the cache.
    #[arg(long, default_value = ":memory:")]
    pub cache: String,
}

/// [`main`].
#[derive(Debug, Error)]
pub enum LwdError {
    /** [`serenity::secrets::TokenError`]. **/ #[error(transparent)] TokenError   (#[from] serenity::secrets::TokenError),
    /** [`serenity::Error`].               **/ #[error(transparent)] SerenityError(#[from] serenity::Error              ),
    /** [`sqlx::Error`].                   **/ #[error(transparent)] SqlxError    (#[from] sqlx::Error                  ),
}

#[tokio::main]
async fn main() -> Result<(), LwdError> {
    Args::parse().r#do().await
}

impl Args {
    pub async fn r#do(self) -> Result<(), LwdError> {
        let mut database = self.cache.parse::<sqlx::sqlite::SqliteConnectOptions>()?.create_if_missing(true).connect().await?;
        
        sqlx::query(r#"CREATE TABLE IF NOT EXISTS database (
            channel INT  NOT NULL,
            message INT  NOT NULL UNIQUE,
            author  INT  NOT NULL,
            reply   INT  NOT NULL UNIQUE,
            updated INT  NOT NULL,
            buttons BOOL NOT NULL
        )"#).execute(&mut database).await?;

        let bot = LargeWetDog {
            database: database.into(),
        };

        ClientBuilder::new(Token::from_env("LWD_TOKEN")?, GatewayIntents::GUILD_MESSAGES | GatewayIntents::MESSAGE_CONTENT)
            .event_handler(Arc::new(bot))
            .activity(serenity::gateway::ActivityData::custom(env!("CARGO_PKG_REPOSITORY")))
            .await?.start().await?;

        Ok(())
    }
}

/// A dog that is large and wet.
#[derive(Debug)]
pub struct LargeWetDog {
    /// The [`sqlx::SqlitePool`].
    pub database: tokio::sync::Mutex<sqlx::sqlite::SqliteConnection>,
}

/** Get the `channel` column. */ fn get_channel_id(row: &sqlx::sqlite::SqliteRow) -> GenericChannelId {GenericChannelId::new(row.get::<i64, _>("channel") as u64)}
/** Get the `reply`   column. */ fn get_reply_id  (row: &sqlx::sqlite::SqliteRow) -> MessageId        {MessageId       ::new(row.get::<i64, _>("reply"  ) as u64)}

impl LargeWetDog {
    /// [`Http::delete_message`], ignoring [`JsonErrorCode::UnknownMessage`].
    pub async fn idempotent_delete_message(&self, context: &Context, channel_id: GenericChannelId, message_id: MessageId) -> Result<bool, serenity::Error> {
        match context.http.delete_message(channel_id, message_id).await {
            Ok(()) => Ok(true),
            Err(serenity::Error::Http(serenity::http::HttpError::UnsuccessfulRequest(e))) if e.error.code == JsonErrorCode::UnknownMessage => Ok(false),
            Err(e) => Err(e)?,
        }
    }

    /// Find replies older than 30 seconds and remove their buttons.
    pub async fn unbutton_old_replies(&self, context: &Context) -> Result<(), LwdError> {
        let mut conn = self.database.lock().await;

        let x = Timestamp::now().unix_timestamp() - 30;

        if sqlx::query("SELECT * FROM database WHERE updated <= $1 AND buttons").bind(x).fetch_optional(&mut *conn).await?.is_none() {
            return Ok(());
        }

        let mut rows = sqlx::query("UPDATE database SET buttons = false WHERE updated <= $1 AND buttons RETURNING *")
            .bind(x)
            .fetch(&mut *conn);

        while let Some(row) = rows.next().await.transpose()? {
            let edit = EditMessage::new()
                .allowed_mentions(Default::default())
                .components(Vec::new())
                .execute(&context.http, get_channel_id(&row), get_reply_id(&row), None).await;

            match edit {
                Ok(_) => {},
                Err(serenity::Error::Http(serenity::http::HttpError::UnsuccessfulRequest(e))) if e.error.code == JsonErrorCode::UnknownMessage => {},
                Err(e) => Err(e)?,
            }
        }

        Ok(())
    }

    /// Update a reply.
    pub async fn update_reply(&self, context: &Context, message: &Message, content: &str) -> Result<(), LwdError> {
        let mut conn = self.database.lock().await;

        let reply_id = sqlx::query("SELECT reply FROM database WHERE message = $1").bind(message.id.get() as i64).fetch_optional(&mut *conn).await?.map(|row| get_reply_id(&row));

        match reply_id {
            Some(reply_id) => {
                let reply = EditMessage::new()
                    .content(content)
                    .allowed_mentions(Default::default())
                    .button(CreateButton::new("Delete").label("Delete"))
                    .execute(&context.http, message.channel_id, reply_id, None).await?;

                sqlx::query("UPDATE database SET (updated, buttons) = ($1, true) WHERE reply = $2")
                    .bind(reply.edited_timestamp.unwrap_or(reply.timestamp).unix_timestamp())
                    .bind(reply.id.get() as i64)
                    .execute(&mut *conn).await?;
            },
            None => {
                let reply = CreateMessage::new()
                    .content(content)
                    .allowed_mentions(Default::default())
                    .button(CreateButton::new("Delete").label("Delete"))
                    .reference_message(message)
                    .execute(&context.http, message.channel_id).await?;

                sqlx::query("INSERT INTO database VALUES ($1, $2, $3, $4, $5, true)")
                    .bind(message.channel_id.get() as i64)
                    .bind(message.id        .get() as i64)
                    .bind(message.author.id .get() as i64)
                    .bind(reply.id          .get() as i64)
                    .bind(reply.edited_timestamp.unwrap_or(reply.timestamp).unix_timestamp())
                    .execute(&mut *conn).await?;
            }
        }

        Ok(())
    }

    /// Delete the reply to the specified [`MessageId`].
    pub async fn delete_reply(&self, context: &Context, message_id: MessageId) -> Result<(), LwdError> {
        let mut conn = self.database.lock().await;

        let row = sqlx::query("DELETE FROM database WHERE message = $1 RETURNING *")
            .bind(message_id.get() as i64)
            .fetch_optional(&mut *conn).await?;

        if let Some(row) = row {
            self.idempotent_delete_message(context, get_channel_id(&row), get_reply_id(&row)).await?;
        }

        Ok(())
    }

    /// Handle the delete button, validating that the clicker is the replyee.
    pub async fn handle_delete_button(&self, context: &Context, interaction: &ComponentInteraction) -> Result<(), LwdError> {
        let mut conn = self.database.lock().await;

        let row = sqlx::query("DELETE FROM database WHERE reply = $1 AND author = $2 RETURNING *")
            .bind(interaction.message.id.get() as i64)
            .bind(interaction.user   .id.get() as i64)
            .fetch_optional(&mut *conn).await?;

        if let Some(row) = row {
            self.idempotent_delete_message(context, get_channel_id(&row), get_reply_id(&row)).await?;
        }

        Ok(())
    }

    /// Handle a delete event.
    pub async fn handle_delete_event(&self, context: &Context, message_id: MessageId) -> Result<(), LwdError> {
        let mut conn = self.database.lock().await;

        let row = sqlx::query("DELETE FROM database WHERE message = $1 OR reply = $1 RETURNING channel, reply")
            .bind(message_id.get() as i64)
            .fetch_optional(&mut *conn).await?;

        if let Some(row) = row {
            self.idempotent_delete_message(context, get_channel_id(&row), get_reply_id(&row)).await?;
        }

        Ok(())
    }

    /// Handle a bulk delete event.
    pub async fn handle_bulk_delete_event(&self, context: &Context, channel_id: GenericChannelId, message_ids: &[MessageId]) -> Result<(), LwdError> {
        let mut conn = self.database.lock().await;

        let mut reply_ids = Vec::new();

        for &message_id in message_ids {
            if let Some(row) = sqlx::query("DELETE FROM database WHERE message = $1 OR reply = $1 RETURNING channel, reply").bind(message_id.get() as i64).fetch_optional(&mut *conn).await? {
                let reply_id = get_reply_id(&row);

                if reply_id != message_id {
                    reply_ids.push(reply_id);
                }
            }
        }

        if !reply_ids.is_empty() {
            context.http.delete_messages(channel_id, &reply_ids, Some("Replyees were bulk deleted")).await?;
        }

        Ok(())
    }
}

#[serenity::async_trait]
impl EventHandler for LargeWetDog {
    async fn dispatch(&self, context: &Context, event: &FullEvent) {
        match event {
            FullEvent::Ready {data_about_bot, ..} => {
                println!("https://discord.com/oauth2/authorize?client_id={0}&scope=bot", data_about_bot.application.id);

                context.http.create_global_command(&CreateCommand::new("help").description("Help").kind(CommandType::ChatInput)).await.unwrap();

                loop {
                    if let Err(e) = self.unbutton_old_replies(context).await {
                        eprintln!("Warning when unbuttoning old replies: {e:?}");
                    }

                    tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
                }
            },
            FullEvent::Message {new_message, ..} => {
                if let ReplyMode::Reply(content) = self.reply_content(context, new_message).await {
                    self.update_reply(context, new_message, &content).await.unwrap();
                }
            },
            FullEvent::MessageUpdate {event: MessageUpdateEvent {message, ..}, ..} => {
                if Timestamp::now().unix_timestamp() - message.edited_timestamp.unwrap_or(message.timestamp).unix_timestamp() > 30 {
                    eprintln!("Ignoring spurious MessageUpdate for stale message.");
                    return;
                }

                match self.reply_content(context, message).await {
                    ReplyMode::Reply(content) => self.update_reply(context, message   , &content).await.unwrap(),
                    ReplyMode::NoReply        => self.delete_reply(context, message.id          ).await.unwrap(),
                    ReplyMode::Interrupted    => {},
                }
            },
            FullEvent::MessageDelete     {            deleted_message_id           , ..} => self.handle_delete_event     (context,              *deleted_message_id          ).await.unwrap(),
            FullEvent::MessageDeleteBulk {channel_id, multiple_deleted_messages_ids, ..} => self.handle_bulk_delete_event(context, *channel_id, multiple_deleted_messages_ids).await.unwrap(),
            FullEvent::InteractionCreate {interaction: Interaction::Component(interaction), ..} if interaction.data.custom_id == "Delete" => self.handle_delete_button(context, interaction).await.unwrap(),
            FullEvent::InteractionCreate {interaction: Interaction::Command(command), ..} if command.data.name == "help" => {
                const DISCORD_HELP: &str = const_str::join!(HELP_LINES, "\n");

                let bot_info = context.http.get_current_application_info().await.unwrap();

                let message = match (bot_info.bot_public, bot_info.id) {
                    (true , id) => format!("{DISCORD_HELP}\nInstall to a server: https://discord.com/oauth2/authorize?client_id={id}&scope=bot"),
                    (false, _ ) => format!("{DISCORD_HELP}\nThis instance is private. Sorry"                                                   ),
                };

                let response = CreateInteractionResponseMessage::new()
                    .content(message)
                    .ephemeral(true);

                command.create_response(&context.http, CreateInteractionResponse::Message(response)).await.unwrap();
            },
            _ => {},
        }
    }
}
