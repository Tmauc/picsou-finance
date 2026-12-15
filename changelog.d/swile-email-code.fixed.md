- **Swile asks for its e-mailed code in a second step.** The e-mail login failed as soon as Swile
  sent a verification code. The form now asks for the e-mail and password first, then for the code,
  and an expired session renews itself when Swile allows it.
- **The Swile code step opens after a correct password.** Swile's request for the code was read as a
  wrong password, and the code was sent back under names Swile does not read.
- **A wrong Swile code no longer loses the login.** The code step stays open after a refusal, offers to
  send a new code, and accepts a code pasted with spaces.
