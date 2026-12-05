//! [`LargeWetDog::reply_content`].

use std::sync::LazyLock;
use std::borrow::Cow;

use regex::{Regex, RegexBuilder};
use serenity::all::*;

use super::LargeWetDog;

mod twitter   ; use twitter   ::*;
mod tumblr    ; use tumblr    ::*;
mod vx_twitter; use vx_twitter::*;



/// A classified url.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ClassifiedUrl<'a> {
    /** The [`UrlClass`]. */ class: UrlClass,
    /** The URL's ID.     */ id   : Cow<'a, str>,
}

/// The class of a URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UrlClass {
    /** Twitter.          */ Twitter    ,
    /** Tumblr.           */ Tumblr     ,
    /** Vxtwitter page 1. */ VxTwitterP1,
}

fn classify_url(url: &str) -> Option<ClassifiedUrl<'_>> {
    match url {
        url if let Some(id) = twitter_url      (url) => Some(ClassifiedUrl {class: UrlClass::Twitter    , id}),
        url if let Some(id) = tumblr_url       (url) => Some(ClassifiedUrl {class: UrlClass::Tumblr     , id}),
        url if let Some(id) = vx_twitter_p1_url(url) => Some(ClassifiedUrl {class: UrlClass::VxTwitterP1, id}),
        _ => None
    }
}



/// A classified embed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ClassifiedEmbed<'a> {
    /** The [`EmbedClass`].   */ class: EmbedClass,
    /** The embed's URL's ID. */ id   : Cow<'a, str>,
}

/// The class of an embed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmbedClass {
    /** A good twitter embed.          */ GoodTwitter   ,
    /** A good tumblr embed.           */ GoodTumblr    ,
    /** A page 1 of 1 vxtwitter embed. */ VxTwitterP1Of1,
    /** A page 1 of 2 vxtwitter embed. */ VxTwitterP1Of2,
    /** A page 2 of 2 vxtwitter embed. */ VxTwitterP2Of2,
}

fn classify_embed(embed: &Embed) -> Option<ClassifiedEmbed<'_>> {
    match embed {
        embed if let Some(id) = good_twitter_embed     (embed) => Some(ClassifiedEmbed {class: EmbedClass::GoodTwitter   , id}),
        embed if let Some(id) = good_tumblr_embed      (embed) => Some(ClassifiedEmbed {class: EmbedClass::GoodTumblr    , id}),
        embed if let Some(id) = vx_twitter_1_of_1_embed(embed) => Some(ClassifiedEmbed {class: EmbedClass::VxTwitterP1Of1, id}),
        embed if let Some(id) = vx_twitter_1_of_2_embed(embed) => Some(ClassifiedEmbed {class: EmbedClass::VxTwitterP1Of2, id}),
        embed if let Some(id) = vx_twitter_2_of_2_embed(embed) => Some(ClassifiedEmbed {class: EmbedClass::VxTwitterP2Of2, id}),
        _ => None
    }
}



/// If and what to reply to a message with.
#[derive(Debug, Clone)]
pub enum ReplyMode {
    /// Reply with the specified content.
    Reply(String),
    /// Don't reply and delete existing reply.
    NoReply,
    /// Don't reply and don't delete existing reply.
    ///
    /// Returned when a message is edited while waiting for embeds.
    ///
    /// The edit event will fire another reply check.
    Interrupted
}

impl LargeWetDog {
    /// Get the content to reply to this message with.
    pub async fn reply_content(&self, context: &Context, msg: &Message) -> ReplyMode {
        let mut urls = super::get_urls::get_urls(&msg.content).filter_map(classify_url).collect::<Vec<_>>();

        if urls.is_empty() {
            return ReplyMode::NoReply;
        }

        let original_edited_timestamp = msg.edited_timestamp;

        let mut msg = Cow::Borrowed(msg);

        for _ in 0..5 {
            if !msg.embeds.is_empty() {
                break;
            }

            tokio::time::sleep(std::time::Duration::from_secs(1)).await;

            msg = Cow::Owned(context.http.get_message(msg.channel_id, msg.id).await.expect("The message to still exist"));

            if msg.edited_timestamp > original_edited_timestamp {
                return ReplyMode::Interrupted;
            }
        }

        let embeds = msg.embeds.iter().filter_map(classify_embed).collect::<Vec<_>>();

        urls.retain(|url| {
            for embed in &embeds {
                if url.id == embed.id {
                    match (url.class, embed.class) {
                        (UrlClass::Twitter    , EmbedClass::GoodTwitter   ) => return false,
                        (UrlClass::Tumblr     , EmbedClass::GoodTumblr    ) => return false,
                        (UrlClass::VxTwitterP1, EmbedClass::VxTwitterP1Of1) => return false,
                        (UrlClass::VxTwitterP1, EmbedClass::VxTwitterP2Of2) => return false,
                        _ => {}
                    }
                }
            }

            true
        });

        if urls.is_empty() {
            return ReplyMode::NoReply;
        }

        let mut rets = urls.into_iter().map(|url| match url {
            ClassifiedUrl {class: UrlClass::Twitter    , id} => format!("https://vxtwitter.com/{id}"   ),
            ClassifiedUrl {class: UrlClass::Tumblr     , id} => format!("https://txtumblr.com/{id}"    ),
            ClassifiedUrl {class: UrlClass::VxTwitterP1, id} => format!("https://vxtwitter.com/{id}/p2"),
        }).collect::<Vec<_>>();

        let mut i = 0;

        while i < rets.len() {
            let mut j = i + 1;

            while j < rets.len() {
                if rets[i] == rets[j] {
                    rets.remove(j);
                } else {
                    j += 1;
                }
            }

            i += 1;
        }

        let mut ret = rets.join("\n");

        if msg.content.contains("||") {
            ret = format!("Found \\|\\|; Assuming all embeds are spoilers\n||{ret}||");
        }

        ReplyMode::Reply(ret)
    }
}
