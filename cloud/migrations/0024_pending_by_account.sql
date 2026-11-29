-- Whether an account may use Teams now depends on whether it waits for
-- approval in any team (TEAMS_ACCESS in src/util.ts), read on every Teams
-- request. The primary key starts with the team, so it needs its own index.
CREATE INDEX pending_by_account ON pending (account_id);
