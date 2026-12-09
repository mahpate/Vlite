#Requires -Version 5.1
<#
Offline HTTP stand-ins for the DD-009 S8 suites' body-read cases (coordinator ruling 5, 2026-12-04). Dot-source it
after the module under test. Nothing here opens a socket or reaches Azure.

A live sender reads a response body after HttpClient hands over the headers (ResponseHeadersRead), and HttpClient's
Timeout does not bound that read. These fakes model exactly that: a response whose headers are in hand and whose
body then stalls. They are C#, compiled by Add-Type as C# 5 so that Windows PowerShell 5.1 builds them too, because
the read under test completes on the thread pool, where a PowerShell class has no runspace. A localhost listener
would instead need a second runspace to answer while the sender blocks, and a host seam in each sender
(management.azure.com becoming 127.0.0.1), which is wider than the handler seam the senders take.
- FixtureBody, a Stream: hands out its bytes in chunks, each after an optional delay, then ends, or stalls until it
  is disposed. A stall that outlives the outer bound ends in an IOException and sets OuterBoundReached, so a read
  that ignores its deadline fails its case within the bound instead of hanging the suite.
- FixtureContent, an HttpContent over a FixtureBody: ReadAsStreamAsync returns the body itself, or stalls the same
  way (stallOpen). Disposed records that the response was disposed: disposing only the stream leaves it false.
- FixtureHandler, an HttpMessageHandler: answers queued responses in order and records each request's method and
  URI and its Authorization header, so a sender runs its own HttpClient request up to the handler. Disposed records
  that the handler was disposed (batch 80: a sender's own client, or a collection's reused one at its end).
#>

if ($PSVersionTable.PSEdition -ceq 'Desktop') { Add-Type -AssemblyName System.Net.Http }
# The hard outer bound of every stall, in milliseconds: the suites' deadlines are a fraction of it.
$script:VLiteS8FakeBodyOuterMilliseconds = 4000
$script:VLiteS8FakeBodySource = @'
using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Threading;
using System.Threading.Tasks;

namespace VLiteS8BodyFake
{
    public sealed class FixtureBody : Stream
    {
        private readonly byte[] data;
        private readonly int chunk;
        private readonly int delay;
        private readonly bool stall;
        private readonly int outer;
        private readonly object gate = new object();
        private readonly ManualResetEventSlim released = new ManualResetEventSlim(false);
        private readonly TaskCompletionSource<int> stalled = new TaskCompletionSource<int>();
        private int position;
        private int reads;
        private int disposed;
        private int outerStarted;
        private int outerReached;

        public FixtureBody(byte[] data, int chunk, int delayMilliseconds, bool stall, int outerBoundMilliseconds)
        {
            this.data = data;
            this.chunk = chunk;
            this.delay = delayMilliseconds;
            this.stall = stall;
            this.outer = outerBoundMilliseconds;
        }

        public int Reads { get { return reads; } }
        public bool Disposed { get { return disposed != 0; } }
        public bool OuterBoundReached { get { return outerReached != 0; } }
        public override bool CanRead { get { return disposed == 0; } }
        public override bool CanSeek { get { return false; } }
        public override bool CanWrite { get { return false; } }
        public override long Length { get { throw new NotSupportedException(); } }
        public override long Position { get { throw new NotSupportedException(); } set { throw new NotSupportedException(); } }
        public override void Flush() { }
        public override long Seek(long offset, SeekOrigin origin) { throw new NotSupportedException(); }
        public override void SetLength(long value) { throw new NotSupportedException(); }
        public override void Write(byte[] buffer, int offset, int count) { throw new NotSupportedException(); }

        private bool Exhausted { get { lock (gate) { return position >= data.Length; } } }

        private int Take(byte[] buffer, int offset, int count)
        {
            if (disposed != 0) { throw new ObjectDisposedException("FixtureBody"); }
            lock (gate)
            {
                int n = Math.Min(Math.Min(count, chunk), data.Length - position);
                Array.Copy(data, position, buffer, offset, n);
                position += n;
                return n;
            }
        }

        private void StartOuterBound()
        {
            if (Interlocked.Exchange(ref outerStarted, 1) != 0) { return; }
            Task.Delay(outer).ContinueWith(delegate(Task t)
            {
                if (disposed == 0 && stalled.TrySetException(new IOException("fixture body: the outer bound ended the stall")))
                {
                    Interlocked.Exchange(ref outerReached, 1);
                    released.Set();
                }
            });
        }

        public override int Read(byte[] buffer, int offset, int count)
        {
            Interlocked.Increment(ref reads);
            if (disposed != 0) { throw new ObjectDisposedException("FixtureBody"); }
            if (!Exhausted)
            {
                if (delay > 0) { released.Wait(delay); }
                return Take(buffer, offset, count);
            }
            if (!stall) { return 0; }
            StartOuterBound();
            released.Wait();
            if (outerReached != 0) { throw new IOException("fixture body: the outer bound ended the stall"); }
            throw new ObjectDisposedException("FixtureBody");
        }

        public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
        {
            Interlocked.Increment(ref reads);
            if (disposed != 0) { throw new ObjectDisposedException("FixtureBody"); }
            if (!Exhausted)
            {
                if (delay <= 0) { return Task.FromResult(Take(buffer, offset, count)); }
                return Task.Delay(delay).ContinueWith<int>(delegate(Task t) { return Take(buffer, offset, count); });
            }
            if (!stall) { return Task.FromResult(0); }
            StartOuterBound();
            return stalled.Task;
        }

        protected override void Dispose(bool disposing)
        {
            if (Interlocked.Exchange(ref disposed, 1) == 0)
            {
                stalled.TrySetException(new ObjectDisposedException("FixtureBody"));
                released.Set();
            }
            base.Dispose(disposing);
        }
    }

    public sealed class FixtureContent : HttpContent
    {
        private readonly FixtureBody body;
        private readonly bool stallOpen;
        private readonly int outer;
        private readonly TaskCompletionSource<Stream> opening = new TaskCompletionSource<Stream>();
        private int disposed;
        private int outerReached;

        public FixtureContent(FixtureBody body, bool stallOpen, int outerBoundMilliseconds)
        {
            this.body = body;
            this.stallOpen = stallOpen;
            this.outer = outerBoundMilliseconds;
        }

        public FixtureBody Body { get { return body; } }
        public bool Disposed { get { return disposed != 0; } }
        public bool OuterBoundReached { get { return outerReached != 0; } }

        protected override Task<Stream> CreateContentReadStreamAsync()
        {
            if (!stallOpen) { return Task.FromResult<Stream>(body); }
            Task.Delay(outer).ContinueWith(delegate(Task t)
            {
                if (disposed == 0 && opening.TrySetException(new IOException("fixture content: the outer bound ended the stall")))
                {
                    Interlocked.Exchange(ref outerReached, 1);
                }
            });
            return opening.Task;
        }

        protected override Task SerializeToStreamAsync(Stream stream, TransportContext context) { return body.CopyToAsync(stream); }

        protected override bool TryComputeLength(out long length)
        {
            length = -1;
            return false;
        }

        protected override void Dispose(bool disposing)
        {
            if (Interlocked.Exchange(ref disposed, 1) == 0)
            {
                opening.TrySetException(new ObjectDisposedException("FixtureContent"));
                body.Dispose();
            }
            base.Dispose(disposing);
        }
    }

    public sealed class FixtureHandler : HttpMessageHandler
    {
        private readonly Queue<HttpResponseMessage> responses = new Queue<HttpResponseMessage>();
        private readonly List<string> requests = new List<string>();
        private readonly List<string> authorizations = new List<string>();
        private int disposed;

        public void Enqueue(HttpResponseMessage response) { lock (responses) { responses.Enqueue(response); } }
        public string[] Requests { get { lock (responses) { return requests.ToArray(); } } }
        public string[] Authorizations { get { lock (responses) { return authorizations.ToArray(); } } }
        // Batch 80: whether the handler was disposed, by its HttpClient or by the sender itself.
        public bool Disposed { get { return disposed != 0; } }

        protected override void Dispose(bool disposing)
        {
            Interlocked.Exchange(ref disposed, 1);
            base.Dispose(disposing);
        }

        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            HttpResponseMessage response;
            lock (responses)
            {
                requests.Add(request.Method.Method + " " + request.RequestUri.AbsoluteUri);
                authorizations.Add(request.Headers.Authorization == null ? "" : request.Headers.Authorization.ToString());
                if (responses.Count == 0) { throw new InvalidOperationException("fixture handler: no response queued"); }
                response = responses.Dequeue();
            }
            response.RequestMessage = request;
            return Task.FromResult(response);
        }
    }
}
'@
if (-not ('VLiteS8BodyFake.FixtureBody' -as [type])) {
    # Windows PowerShell compiles against .NET Framework, where System.Net.Http is not a default reference.
    if ($PSVersionTable.PSEdition -ceq 'Desktop') {
        Add-Type -TypeDefinition $script:VLiteS8FakeBodySource -ReferencedAssemblies ([Net.Http.HttpClient].Assembly.Location)
    } else { Add-Type -TypeDefinition $script:VLiteS8FakeBodySource }
}

function New-VLiteS8FakeBody([byte[]]$Bytes = [byte[]]::new(0), [int]$Chunk = 65536, [int]$DelayMilliseconds = 0, [switch]$Stall) {
    # A body of these bytes, Chunk at a time, each read after DelayMilliseconds; with Stall it then stalls.
    return [VLiteS8BodyFake.FixtureBody]::new($Bytes, $Chunk, $DelayMilliseconds, [bool]$Stall, $script:VLiteS8FakeBodyOuterMilliseconds)
}

function New-VLiteS8FakeResponse([int]$Status = 200, $Headers = @{}, $Body = $null, [switch]$StallOpen) {
    # An HttpResponseMessage as a handler hands it over: its status and headers in hand, its content a FixtureContent
    # over Body. Content-* headers go on the content, as HttpClient puts them.
    if ($null -eq $Body) { $Body = New-VLiteS8FakeBody }
    $response = [Net.Http.HttpResponseMessage]::new([Enum]::ToObject([Net.HttpStatusCode], $Status))
    $response.Content = [VLiteS8BodyFake.FixtureContent]::new($Body, [bool]$StallOpen, $script:VLiteS8FakeBodyOuterMilliseconds)
    if ($null -ne $Headers) {
        foreach ($key in @($Headers.get_Keys())) {
            $collection = $response.Headers
            if ([string]$key -like 'Content-*') { $collection = $response.Content.Headers }
            $null = $collection.TryAddWithoutValidation([string]$key, [string]$Headers[$key])
        }
    }
    return $response
}

function Measure-VLiteS8Read([scriptblock]$Action) {
    # Runs one read that may stall: its result, its message ('' when it returned) and its milliseconds.
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $outcome = @{ Result = $null; Message = '' }
    try { $outcome.Result = & $Action } catch { $outcome.Message = $_.Exception.Message }
    $outcome.Milliseconds = $clock.ElapsedMilliseconds
    return $outcome
}
