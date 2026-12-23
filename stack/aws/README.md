# aws

One signed JSON call to a service of AWS, for the crates that speak to one:
[`cloud-db`](../cloud-db/README.md) and
[`cloud-jobs`](../cloud-jobs/README.md). An app uses those.

## Read this first

This is plain Rust, **tested and not proved**, and it has had **no outside
review**. It was **never run against a real service**.

```rust
let api = Api::new("dynamodb", "application/x-amz-json-1.0", "eu-central-1", Keys::from_env()?, roots)?;
let answer = api.call("DynamoDB_20120810.GetItem", &asked)?;
```

## Keys

- `Keys::from_env()` reads `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and
  `AWS_SESSION_TOKEN`, as AWS Lambda sets them.
- `Keys::of(Credentials::of_task_role(None)?)` are the keys of the role that a
  container on ECS or EKS runs as. They are
  [replaced before they run out](../object-store/README.md#the-role-of-a-container-on-aws),
  for all clones at once: make one `Credentials` and give a clone to each client,
  also to `object-store` and `secret-store`. When there are none, a call gives
  `Error::Role` and sends nothing.
- `Keys::new` takes any others.

## The properties it keeps

Tested in `src/tests.rs`:

- a key or a session token is never in `Debug` output or in an error. An
  error has the service's word for it (such as `ThrottlingException`), never
  its message or any other part of the answer;
- requests go out over https, or over plain http to this machine only;
- each is signed with Signature Version 4, with its body and the session
  token;
- an answer has a size limit, 1 MiB unless the crate above says otherwise;
- base64 is read strictly.

## Limits

- A call is sent once. Whether a second try does harm is for the caller to
  know.
- Temporary keys that the caller or the environment gives are not renewed, and
  the address where a virtual machine gets its keys is not asked.
