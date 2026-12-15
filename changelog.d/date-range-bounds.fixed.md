- **A date outside 1900-2200 is refused instead of failing on PostgreSQL.** Such a date in a period or
  history address answered with a server error; it is now a plain invalid request.
