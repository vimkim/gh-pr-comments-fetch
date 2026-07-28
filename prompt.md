create a rust program that fetches all comments from a PR url and save to a pr-comments directory.

the directory must contain md files, each file is about one comment.

each md file must contain all information about the comment (the content, url, body, author, what category it is, the commit id, which part of the code the comment is refering to, the code exerps), enough info for an ai agent to know all the contexts of the comment. The agent must also be able to reply to it.


use github pr comments skill to know how to fetch all kinds of comments.

the dir must contain a index.md file that contains basic info about the comment (datetime, author, url, content summary.., filename) so that the ai agent must know where to find, what to do.

the filename must contain some identifier so that the ai agent can find it by index md.

the pr-comments directory must contain AGENTS.md and CLAUDE.md file (auto-generated) that tells AI what to do.

Ask any questions if you have ambiguities.
