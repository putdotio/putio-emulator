`putemu` is a put.io that runs on your own machine. Use it to build and test a
put.io client without an account or a network connection.

```sh
brew install putdotio/tap/putemu
putemu start
```

- It runs on Linux and on Macs with Apple silicon.
- You can sign in, manage files and play a video.
- Transfers and uploads are missing.
- Files, names and videos are made up. Nothing leaves your machine.
- A request that it does not know gets status 501 and the name of the missing part.
