YAGNI, You aren't gonna need it- do not build things for future usecases unless explicity stated in the plan
DRY Dont repeat yourself- if you have to use the same code more than twice extract it and call the new code from all places
KISS (Keep it simple stupid) - Start with the simplest solution, and build features from there.
Fail fast fail forward - Failure should be fast obvous and loud
Keep the code clear - Prioritize keeping the code easily readable by humans and llms, choose variable and function names that express it's use
verify Changes - Always make sure you have checked changes in an e2e manner by spinning up the software and driving it manually and confirming it worked before claiming done to the user

Journal - Keep track of all changes and the intent for those changes inside of a file called AI_JOURNAL.md it should be a way for a human or an llm to easily understand the history of what was built and more importantly why it was built and with what tools. Never ever put sensitive information in this journal, it is tracked so it should be secure, treat it like a commited env file. Be sure to add new entries to the journal to the top of the journal file along with the date and time of the changes.
