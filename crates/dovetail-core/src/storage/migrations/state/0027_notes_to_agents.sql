-- What Dovetail sends into a session has a kind of its own, so that a client can leave it out.
-- Until now it was a notice like those for the user, told apart by its first word alone.
UPDATE conversation_entries SET kind = 'to_agent'
 WHERE kind = 'notice' AND substr(text, 1, 10) = 'Dovetail: ';
