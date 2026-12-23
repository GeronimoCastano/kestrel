# Payments

A shop needs three parts: an app, your server and a payment company. The company shows its
own page for the card, so no card number reaches your code. Stripe's page also offers
[Apple Pay](https://docs.stripe.com/apple-pay) and Google Pay to devices that have them.

[`examples/shop`](https://github.com/GeronimoCastano/kestrel/tree/main/examples/shop) is a
complete server for Stripe and PayPal. `tests/shop_example.rs` runs it against a pretend
Stripe and PayPal, without an account.

## What happens

1. The app sends your server an item and a count, without a price.
2. The server works out the price, asks the company for a payment page and saves the order
   as `waiting`.
3. The app opens the page in the browser.
4. The company tells your server that the money arrived. The server marks the order `paid`.
5. The app asks your server for the state of the order.

## Rules that the example keeps

- **The server sets the price.** A changed app can send any number.
- **Secret keys stay on the server.** Anyone can read a key inside an app. Keep them in
  environment variables, outside the source.
- **The last page proves nothing.** Anyone can open its address. An order counts as paid after
  Stripe's signed message, or after PayPal's reply to the server's own request.
- **Check the signature first.** `signedByStripe` compares with `encoding.sameSecret` and
  refuses a message older than five minutes.
- **Compare the amount and the currency** with the saved order.
- **Count a payment once.** Companies repeat their messages. The example changes a row only
  while its state is `waiting`, so one message wins and the order is packed once.
- **Send an idempotency key.** After a lost reply, the same request again gives the same page.
- **Count money in whole cents**, as an `Int`.

## Run it

You need a test account at the company. Stripe's test keys start with `sk_test_` and move
no money.

```sh
cd examples/shop
export SHOP_HOME="http://localhost:8080"
export STRIPE_KEY="sk_test_..." STRIPE_WEBHOOK_SECRET="whsec_..."
export PAYPAL_ID="..." PAYPAL_SECRET="..."
kestrel run main.kes
```

```sh
curl -d '{"item":"mug","count":2}' localhost:8080/orders
```

Stripe cannot reach `localhost`. Its command-line tool forwards the messages and prints the
`whsec_` value to use: `stripe listen --forward-to localhost:8080/stripe`.

The example talks to PayPal's sandbox. Set `PAYPAL_API=https://api-m.paypal.com` for real
payments. Run one real test payment with each company before you open the shop.

## Before you sell

- **App stores.** Physical goods and services outside the app can use Stripe, PayPal or Apple
  Pay. Digital goods that people use inside the app usually have to use the store's own
  billing. Read the current rules of [Apple](https://developer.apple.com/app-store/review/guidelines/)
  and [Google](https://support.google.com/googleplay/android-developer/answer/9858738).
- **HTTPS.** Put a proxy or a host's load balancer in front of the server.
- **Refunds, taxes and receipts** are not in the example. Both companies offer them in their
  dashboards.
