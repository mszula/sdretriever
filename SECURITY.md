# Security

SDRetriever runs entirely in the browser and has no server. The risks are therefore about data coming from outside: a
crafted radio signal that makes the app run code, read other data or show a forged result as confirmed.

The published site sends a Content-Security-Policy (`app/tools/csp.ts`): only the app's own files run, and the page can
talk only to its own address, the map's tiles, CelesTrak (the orbits of satellites) and the counter of visits. A way
around it is worth a report by itself.

## Reporting

Please don't open a public issue. Use
[private vulnerability reporting](https://github.com/mszula/sdretriever/security/advisories/new) and describe what
happens, how to reproduce it and which version you used.

A leak of location data counts too, for example an export or a request that reveals where the user is without saying
so.

## Versions

Every push to `main` is a version of its own, and <https://sdretriever.dx9.eu> serves the latest one. Only that one gets
fixes. The number is at the bottom of every page.

Problems in the packages we use belong to their projects:
[rtl_433](https://github.com/merbanan/rtl_433/issues), [webrtlsdr](https://github.com/jtarrio/webrtlsdr/issues). Tell
us as well if SDRetriever makes them worse.
