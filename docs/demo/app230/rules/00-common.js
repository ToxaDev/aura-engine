// The app's rules, run by the engine built into the app and the streamer
// (crates/aura-rules): each file adds its functions to `rules`; they take
// and give JSON values. They change with an interface update.
//
// 00-common.js: helpers the other files share (`rules._`).
rules._ = rules._ || {};
