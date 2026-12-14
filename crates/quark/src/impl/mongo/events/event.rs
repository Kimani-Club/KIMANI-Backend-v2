use crate::models::event::EventGuestStats;
use crate::models::event::{Event, EventHost, PartialEvent};
use crate::models::guest::{EventGuest, GuestStatus};
use crate::models::saved_event::SavedEvent;
use crate::models::user::User;
use crate::{AbstractEvents, Error, Result};
use bson::Document;
use iso8601_timestamp::Timestamp;
use mongodb::bson::doc;

use super::super::MongoDb;

static COL: &str = "events";
static SAVED_EVENTS_COL: &str = "saved_events";
static GUESTS_COL: &str = "event_guests";

#[async_trait]
impl AbstractEvents for MongoDb {
    async fn fetch_event(&self, user_id: Option<&str>, id: &str) -> Result<Event> {
        let mut event: Event = self.find_one_by_id(COL, id).await?;

        // Fetch host details
        let host_details = fetch_user_details(self, &event.hosts).await?;
        event.host_details = Some(host_details);

        // Fetch sponsor details
        let sponsor_details = fetch_user_details(self, &event.sponsors).await?;
        event.sponsor_details = Some(sponsor_details);

        // Fetch guest statistics
        let guests = self
            .find::<EventGuest>(GUESTS_COL, doc! { "event_id": &event.id })
            .await?;

        let stats = EventGuestStats {
            total_invited: guests.len() as i32,
            total_going: guests
                .iter()
                .filter(|g| matches!(g.status, GuestStatus::Approved))
                .count() as i32,
            total_pending: guests
                .iter()
                .filter(|g| matches!(g.status, GuestStatus::Pending))
                .count() as i32,
            total_rejected: guests
                .iter()
                .filter(|g| matches!(g.status, GuestStatus::Rejected))
                .count() as i32,
        };

        event.guest_stats = Some(stats);

        // Check saved status
        if let Some(user_id) = user_id {
            event.is_saved = Some(self.is_event_saved(user_id, id).await?);
        }

        Ok(event)
    }
    async fn insert_event(&self, event: &Event) -> Result<()> {
        self.insert_one(COL, event).await.map(|_| ())
    }

    async fn update_event(&self, id: &str, event: &PartialEvent) -> Result<()> {
        self.update_one_by_id(COL, id, event, vec![], None).await?;
        Ok(())
    }

    async fn delete_event(&self, id: &str) -> Result<()> {
        self.delete_one_by_id(COL, id).await.map(|_| ())
    }

    async fn fetch_events<'a>(
        &self,
        user_id: Option<&str>,
        ids: &'a [String],
    ) -> Result<Vec<Event>> {
        let mut events: Vec<Event> = if ids.is_empty() {
            // Use find with sort option to get events sorted by start_date in ascending order
            self.find_with_options(
                "events",
                doc! {},
                mongodb::options::FindOptions::builder()
                    .sort(doc! { "start_date": 1 })
                    .build(),
            )
            .await?
        } else {
            self.find("events", doc! { "_id": { "$in": ids } }).await?
        };

        for event in &mut events {
            // Fetch host details
            let host_details = fetch_user_details(self, &event.hosts).await?;
            event.host_details = Some(host_details);

            // Fetch sponsor details
            let sponsor_details = fetch_user_details(self, &event.sponsors).await?;
            event.sponsor_details = Some(sponsor_details);

            // Set saved status
            if let Some(user_id) = user_id {
                event.is_saved = Some(self.is_event_saved(user_id, &event.id).await?);
            } else {
                event.is_saved = None;
            }
        }

        Ok(events)
    }

    async fn toggle_saved_event(&self, user_id: &str, event_id: &str) -> Result<(Event, bool)> {
        let saved_id = format!("{}:{}", user_id, event_id);

        // Fetch the event first
        let event = self.fetch_event(Some(user_id), event_id).await?;

        if event.is_saved.unwrap_or(false) {
            // Unsave - delete the record
            self.delete_one_by_id(SAVED_EVENTS_COL, &saved_id).await?;
            Ok((event, false))
        } else {
            // Save - create new record
            let saved = SavedEvent {
                id: saved_id,
                user_id: user_id.to_string(),
                event_id: event_id.to_string(),
                created_at: Timestamp::now_utc().to_string(),
            };

            self.insert_one(SAVED_EVENTS_COL, &saved).await?;
            Ok((event, true))
        }
    }

    async fn is_event_saved(&self, user_id: &str, event_id: &str) -> Result<bool> {
        let saved_id = format!("{}:{}", user_id, event_id);

        let exists = self
            .col::<SavedEvent>(SAVED_EVENTS_COL)
            .find_one(doc! { "_id": saved_id }, None)
            .await
            .map_err(|_| Error::DatabaseError {
                operation: "find_one",
                with: SAVED_EVENTS_COL,
            })?;

        Ok(exists.is_some())
    }

    async fn get_saved_events(&self, user_id: &str) -> Result<Vec<Event>> {
        // First get all saved event IDs for this user
        let saved = self
            .find(SAVED_EVENTS_COL, doc! { "user_id": user_id })
            .await?;

        let event_ids: Vec<String> = saved
            .iter()
            .map(|s: &SavedEvent| s.event_id.clone())
            .collect();

        // Then fetch all those events
        if event_ids.is_empty() {
            Ok(vec![])
        } else {
            let mut events: Vec<Event> =
                self.find(COL, doc! { "_id": { "$in": event_ids } }).await?;

            // Set is_saved to true since these are saved events
            for event in &mut events {
                let host_details = fetch_user_details(self, &event.hosts).await?;
                event.host_details = Some(host_details);

                // Fetch sponsor details
                let sponsor_details = fetch_user_details(self, &event.sponsors).await?;
                event.sponsor_details = Some(sponsor_details);
                event.is_saved = Some(true);
            }

            Ok(events)
        }
    }

    async fn get_user_events(&self, user_id: &str) -> Result<Vec<Event>> {
        let mut events: Vec<Event> = self.find(COL, doc! { "created_by": user_id }).await?;

        for event in &mut events {
            // Fetch host details
            let host_details = fetch_user_details(self, &event.hosts).await?;
            event.host_details = Some(host_details);

            // Fetch sponsor details
            let sponsor_details = fetch_user_details(self, &event.sponsors).await?;
            event.sponsor_details = Some(sponsor_details);

            // Set saved status
            event.is_saved = Some(self.is_event_saved(user_id, &event.id).await?);
        }

        Ok(events)
    }

    async fn add_guest(&self, guest: &EventGuest) -> Result<()> {
        self.insert_one(GUESTS_COL, guest).await.map(|_| ())
    }

    async fn update_guest_status(
        &self,
        event_id: &str,
        guest_id: &str,
        status: GuestStatus,
    ) -> Result<()> {
        let status_str: String = status.into();
        self.col::<Document>(GUESTS_COL)
            .update_one(
                doc! { "_id": guest_id, "event_id": event_id },
                doc! { "$set": { "status": &status_str } },
                None,
            )
            .await
            .map_err(|_| Error::DatabaseError {
                operation: "update_one",
                with: GUESTS_COL,
            })?;

        // Every approval path goes through here, so this is where a member's
        // ticket number is given. Never fails the status change itself.
        if status_str == "Approved" {
            if let Err(err) = self.assign_ticket(event_id, guest_id).await {
                warn!("[ticket] could not number guest {}: {:?}", guest_id, err);
            }
        }
        Ok(())
    }

    async fn get_event_guests(&self, event_id: &str) -> Result<Vec<EventGuest>> {
        self.find(GUESTS_COL, doc! { "event_id": event_id }).await
    }

    async fn get_guest(&self, event_id: &str, guest_id: &str) -> Result<EventGuest> {
        self.find_one::<EventGuest>(GUESTS_COL, doc! { "_id": guest_id, "event_id": event_id })
            .await
    }
}

static TICKET_COUNTERS_COL: &str = "event_ticket_counters";

impl MongoDb {
    /// Gives an approved member their per-event ticket: the next number from
    /// the event's counter (#001, #002…) and a random code for the QR. Kept on
    /// re-approval; companions ride on their member's ticket ("+2").
    async fn assign_ticket(&self, event_id: &str, guest_id: &str) -> Result<()> {
        let guest = self.get_guest(event_id, guest_id).await?;
        // Same companion test as business-api's isCompanion.
        let points_elsewhere = |link: &Option<String>| link.as_deref().map_or(false, |p| p != guest.id);
        let companion = guest.is_plus_one == Some(true)
            || points_elsewhere(&guest.plus_one_of)
            || points_elsewhere(&guest.parent_guest_id);
        if guest.confirmation_number.is_some() || companion {
            return Ok(());
        }

        let db_err = |operation| Error::DatabaseError {
            operation,
            with: TICKET_COUNTERS_COL,
        };
        let counter = self
            .col::<Document>(TICKET_COUNTERS_COL)
            .find_one_and_update(
                doc! { "_id": event_id },
                doc! { "$inc": { "seq": 1 } },
                mongodb::options::FindOneAndUpdateOptions::builder()
                    .upsert(true)
                    .return_document(mongodb::options::ReturnDocument::After)
                    .build(),
            )
            .await
            .map_err(|_| db_err("find_one_and_update"))?
            .ok_or_else(|| db_err("find_one_and_update"))?;
        let number = match counter.get("seq") {
            Some(bson::Bson::Int32(n)) => *n,
            Some(bson::Bson::Int64(n)) => *n as i32,
            _ => return Err(db_err("find_one_and_update")),
        };

        // Guarded on "no number yet": two approvals racing leave a gap in the
        // numbering, never two numbers on one ticket.
        self.col::<Document>(GUESTS_COL)
            .update_one(
                doc! {
                    "_id": guest_id,
                    "event_id": event_id,
                    "confirmation_number": { "$exists": false }
                },
                doc! { "$set": {
                    "confirmation_number": number,
                    "ticket_code": nanoid::nanoid!(24),
                } },
                None,
            )
            .await
            .map_err(|_| db_err("update_one"))?;
        Ok(())
    }
}

// Helper function to fetch user details
async fn fetch_user_details(db: &MongoDb, user_ids: &[String]) -> Result<Vec<EventHost>> {
    let mut hosts = Vec::new();

    for id in user_ids {
        if let Ok(user) = db.find_one::<User>("users", doc! { "_id": id }).await {
            hosts.push(EventHost {
                id: user.id,
                username: user.username,
                avatar: user.avatar,
            });
        }
    }

    Ok(hosts)
}
