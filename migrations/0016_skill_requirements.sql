-- Skills each type needs, from the SDE's typeDogma table (requiredSkill1..6 and their levels).
-- Used to show what a skill needs and what it unlocks.

CREATE TABLE sde_type_skills (
    type_id  INTEGER  NOT NULL,
    skill_id INTEGER  NOT NULL,
    level    SMALLINT NOT NULL,
    PRIMARY KEY (type_id, skill_id)
);

CREATE INDEX sde_type_skills_skill ON sde_type_skills (skill_id);

-- Re-import the SDE on the next check so the new table fills in.
DELETE FROM sde_meta;
