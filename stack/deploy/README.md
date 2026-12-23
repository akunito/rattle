# deploy

Deploy files for common container hosts, written from one description of the app: Fly.io's `fly.toml`, a Cloud Run service, an Amazon ECS template, an Oracle Cloud container instance, Cloudflare Containers with the Worker in front, and a Kubernetes Deployment with its Service. Pair it with the image from [`cloud`](../cloud/README.md). Tracking: [#286](https://github.com/openrattleorg/rattle/issues/286).

```sh
stack/test.sh deploy                       # builds $STACK_OUT/deploy too
$STACK_OUT/deploy fly notes ghcr.io/you/notes:1.0 > fly.toml && fly deploy
$STACK_OUT/deploy cloud-run notes ghcr.io/you/notes:1.0 > service.yaml && gcloud run services replace service.yaml
$STACK_OUT/deploy ecs notes ghcr.io/you/notes:1.0 > template.yaml && aws cloudformation deploy --stack-name notes --template-file template.yaml --capabilities CAPABILITY_IAM --region us-east-1
$STACK_OUT/deploy container-instances notes ghcr.io/you/notes:1.0 > instance.json && oci container-instances container-instance create --from-json file://instance.json --compartment-id COMPARTMENT --availability-domain DOMAIN --vnics '[{"subnetId": "SUBNET"}]' --region eu-frankfurt-1
$STACK_OUT/deploy cloudflare-containers notes registry.cloudflare.com/ACCOUNT/notes@sha256:DIGEST > wrangler.json && $STACK_OUT/deploy cloudflare-containers-worker notes registry.cloudflare.com/ACCOUNT/notes@sha256:DIGEST > index.js && npx wrangler deploy
$STACK_OUT/deploy kubernetes notes ghcr.io/you/notes:1.0 | kubectl apply -f -
```

From code, set more than the defaults (port 8080, `/health`, 256 MB, one to three instances):

```rust
use deploy::{cloud_run, fly, App};
let app = App::new("notes", "ghcr.io/you/notes:1.0")?.instances(0, 5)?.region("ams")?;
std::fs::write("fly.toml", fly::fly_toml(&app))?;
// Each host has its own names for regions: this is Cloud Run's in the Netherlands.
let app = app.region("europe-west4")?;
std::fs::write("service.yaml", cloud_run::service_yaml(&app))?;
```

The public `cloud_run::service_yaml(&app)` function generates the Cloud Run service YAML from `App` (image, region, port, health path, memory and instance limits), without including a secret.

On Amazon ECS and Oracle Cloud the region is a flag of the command, so `region` is not in the file. Both writers give an error when the app asks for more than the host has:

- **Amazon ECS** (`ecs::template_yaml`): an Express service on Fargate, with a load balancer, an HTTPS address and scaling. It needs the default VPC of the region. The memory goes up to the next size that Fargate has, at most 60 GB, and at least one task always runs. The template makes the two roles that ECS needs, so the command asks for `CAPABILITY_IAM`.
- **Oracle Cloud** (`container_instances::instance_json`): one container instance with one x86-64 OCPU and whole GB of memory, at most 64. It does not scale, so `max` is not used and a `min` above 1 is refused. It has no HTTPS of its own: put a load balancer in front.

## Cloudflare Containers

A container there has no address of its own. A Durable Object holds it, and a small Worker sends each request to one of them, so there are two files: `cloudflare::wrangler_json` and `cloudflare::worker_js`.

- **The image** has to be in Cloudflare's own registry, for linux/amd64, and is named by its digest. `npx wrangler containers push notes:1.0` puts one there, and `docker inspect --format '{{json .RepoDigests}}'` with the name it got tells the digest. Any other name is refused, as Cloudflare would refuse it.
- **Nothing runs without a request.** So `min` has to be 0. A container without a request for ten minutes is stopped, and its disk is empty when it starts again.
- **At most `max` containers run**, and each request goes to one of them at random. A person's next request can meet another one: keep sessions and data outside, in a database, or set `max` to 1.
- **The size** is the smallest of Cloudflare's six that has the memory, at most 12 GB. The Worker chooses it.
- **The first request waits** until the health path answers 200. After 30 seconds the container is stopped and the answer is 503. The health is asked for at a start and after a lost connection, not all the time.
- **A request is never sent twice.** If the app breaks off, the client gets 502, since the app may have acted on it already.
- **The Worker's variables and secrets are the app's.** `npx wrangler secret put DATABASE_URL` is enough. `PORT` is always the one of the file.
- **Plain HTTP is sent to HTTPS.** `X-Forwarded-Proto` and `X-Forwarded-For` are written by the Worker, so the app may believe them: what a client sends in them is thrown away.

The files use the way of scheduling that Cloudflare calls `durable_object`, since it has marked the older one as deprecated and an app cannot change from one to the other. Nobody has deployed them to a real account yet.

## What each file does

| Each file | Why |
|---|---|
| Names the image, gives the app `PORT`, and probes the health path | The host only sends traffic to a healthy instance |
| Kubernetes and Oracle Cloud: non-root user 65534, read-only root, every capability dropped; Kubernetes also no service-account token | The host runs whatever the pod asks for, so the manifest asks for the least |
| Fly, Cloud Run and Amazon ECS: TLS ends in front; on the first two `min 0` lets them stop when idle | These hosts run the image's own user, which `cloud` makes non-root |
| A name, image, path or region that could break out of its place is refused | Nothing from a caller can add a key to the file |
| Every name, image, path and region is written in double quotes | YAML would read a bare `true`, `null` or `12345` as a boolean, null or number, and refuse a bare `-` or `x:` |

No file here ever holds a secret. Keep secrets in the host (`fly secrets`, Secret Manager, `wrangler secret put`, a Kubernetes Secret).

## Run the tests

```sh
stack/test.sh deploy
WORKERD=/path/to/workerd DEPLOY=$STACK_OUT/deploy python3 stack/deploy/worker_test.py
```

The second one runs the Worker for Cloudflare in `workerd`, Cloudflare's own runtime, which comes with `wrangler`. A stand-in takes the place of the container. CI has no `workerd`, so it does not run there.
