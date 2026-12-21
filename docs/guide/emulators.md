# Emulators

FireCraft can connect to the Firebase emulators. They run on your computer with data of their
own, so nothing you do in them can change a real project. It is the risk-free way to try
FireCraft.

## When to use it

- To try FireCraft before you connect a real project.
- To work against your local development data.

## What you need

- The Firebase CLI, installed.
- The emulators running. Start them in your Firebase project's folder with:

  ```text
  firebase emulators:start
  ```

Google documents how to install and configure the emulators on its page
<https://firebase.google.com/docs/emulator-suite/install_and_configure>.

FireCraft uses four of them. Their default ports:

| Emulator | Default port |
| --- | --- |
| Cloud Firestore | 8080 |
| Authentication | 9099 |
| Realtime Database | 9000 |
| Cloud Storage | 9199 |
| Emulator Hub (used to find the others) | 4400 |
| Emulator UI (used to learn the project) | 4000 |

## Finding the emulators that run

FireCraft asks the Emulator Hub which emulators run. When no hub answers, it asks each emulator at
its default port. In the desktop app it also reads the small files that the emulators leave on
your computer while they run. FireCraft only asks; it changes nothing in the emulators, and it
never adds a connection by itself.

In the desktop app, FireCraft looks:

- once when it starts, while **Find emulators at start** is on (it is on by default, in
  **Settings**, under **Behavior**);
- when you open **Connect to the emulators** in **Add connection**;
- when you choose **Find emulators**, or **Find emulators again**.

What it finds is listed on **Home** under **Emulators found on this computer**. FireCraft does not
keep looking: an emulator you stop leaves the list at the next look, and comes back when it runs
again.

If your emulators use other ports than the defaults, set **Emulator Hub port** and **Emulator UI
port** in **Settings**, under **Behavior**, or type their addresses when you add them.

## Adding an emulator connection

1. On **Home**, choose **Add project**. In **Add connection**, choose **Connect to the
   emulators**. (Or, on **Home**, choose the button beside an emulator that FireCraft found, such
   as "Add Cloud Firestore at 127.0.0.1:8080".)
2. The emulators found are listed, each with a button such as "Use Cloud Firestore at
   127.0.0.1:8080". Or choose the emulators yourself and type the address of each, as
   `host:port`, in its field (such as "Cloud Firestore address"). The addresses are prefilled
   with the defaults.
3. **Project ID**: leave it empty to use the project the emulators run for, which the Emulator UI
   or the emulators' files name. Type it when neither does.
4. Give the connection a **Name**, and tick **Read-only** if you want.
5. Choose **Add and test**.

The connection is saved first, then each emulator is asked whether it runs. So you can add an
emulator that is stopped: it works as soon as you start it.

If the emulators run for another project than the one you typed, nothing is saved, and FireCraft
says which project they run for. Leave the project ID empty, or start the emulators for your
project.

An emulator connection is always tagged **Local**, and the tag cannot be changed.

## Emulators on another computer or in a container

The desktop app can reach emulators on another host. Type the address as `host:port`, where the
host is a host name, an IPv4 address, or an IPv6 address in brackets.

- Plain `http`: Requests travel over the network in clear: anyone on that network can read
  and change them, the emulators' admin token included. FireCraft warns before it saves, and you
  confirm with **Add without encryption**. The connection then shows **Not encrypted** wherever it
  appears. Use this only on a network you trust.
- `https`: For an emulator behind a TLS proxy, type `https://host:port`. FireCraft checks the
  proxy's certificate as it does for any other host.

## In the web app

- The web app reaches emulators on this computer only, at `127.0.0.1`, `[::1]` or `localhost`,
  over `http`. Its security policy is fixed when it is built, so it cannot reach another host.
  The desktop app can.
- The web app never looks for emulators by itself. It looks when you choose **Find emulators**.
  Your browser may ask whether the page may reach devices on your local network: allow it to find
  emulators, or add one by its address instead.
- Some browsers do not let a page served over HTTPS reach this computer. The web app then says
  so, and cannot find or reach the emulators; use the desktop app.

## Is it running?

A connection's overview lists its emulators under **Emulators**, each with one of these states. It
checks them again each time you come back to the connection.

| State | What it means |
| --- | --- |
| **Running** | The emulator answered |
| **Stopped** | Nothing answers at its address. Start the emulators with `firebase emulators:start`; the connection works again as soon as the emulator answers |
| **Something else answers** | Another program answers at that address. Check the port in the project's `firebase.json`, or stop the other program |
| **No usable answer** | The emulator gave an answer FireCraft could not use. Test again once it has started |
| **Not checked yet** | Not checked in this session: **Test again** asks it whether it runs |

## What FireCraft keeps

- The connection's settings and the address of each emulator.
- No credential: the emulators take none. FireCraft sends them the emulators' own fixed admin
  token, never a credential of yours.

## Ending it

**Remove** in the connection's menu removes it. There is nothing to revoke.

Requirements: CON-030, CON-031, CON-032, CON-033, CON-034, CON-035, CON-117, CON-118, CON-119,
CON-120, CON-121, CON-122, CON-123.
