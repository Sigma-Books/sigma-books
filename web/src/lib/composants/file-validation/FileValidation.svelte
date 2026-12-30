<!--
	File de validation (L4, PR 16b ; L4-32) : les propositions de l'IA au brouillard, groupées par
	pièce, avec l'image rasterisée de la pièce à côté de l'écriture proposée, le niveau de confiance
	et ses raisons, les alertes et les doublons proposés. Actions : valider (une écriture), corriger
	(écran de saisie du brouillon), décider d'un doublon. Le lot des « élevés » est la PR 16c.

	Le serveur décide de tout (niveau, éligibilité, droits). **Tout ce qui vient d'un document ou du
	modèle (libellé, raisons, alertes) est du texte** : aucun `{@html}`. L'image est un `<img>` de la
	route de l'API (même origine), jamais le PDF d'origine ni une adresse de stockage.
-->
<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { onMount } from 'svelte';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import { lireBrouillon, validerBrouillon, type Brouillon } from '#lib/api/brouillard.ts';
	import {
		adresseImage,
		deciderDoublon,
		listerDoublons,
		listerFile,
		listerPages,
		MOTIF_DECISION_MAX,
		type DecisionPaire,
		type Doublon,
		type PageFile,
		type PageImage,
		type Proposition
	} from '#lib/api/file-validation.ts';
	import { lireUuid, type Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { ROLES_SAISIE } from '#lib/contexte-dossier.ts';
	import { afficherDate } from '#lib/dates.ts';
	import {
		actionFile,
		aPlat,
		classeNiveau,
		grouperParPiece,
		libelleAlerte,
		libelleDecision,
		libelleEtatPiece,
		libelleMotifDoublon,
		libelleMotifIneligibilite,
		libelleNiveau,
		libelleOrigine,
		libelleProposition,
		libelleRaison,
		motifDecisionAdmis,
		voisine
	} from '#lib/file-validation.ts';
	import { formaterMontant } from '#lib/montants.ts';
	import type { Regional } from '#lib/regional.ts';
	import MessageErreur from '../MessageErreur.svelte';
	import MessageMetier from '../MessageMetier.svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		/** Devise, échelle et locale du dossier : montants et dates affichés. */
		regional: Regional;
		role: string;
		initiale: PageFile;
	}

	let { cabinet, dossier, regional, role, initiale }: Props = $props();

	// svelte-ignore state_referenced_locally
	let propositions = $state<Proposition[]>(initiale.propositions);
	// svelte-ignore state_referenced_locally
	let suivant = $state<string | null>(initiale.suivant ?? null);
	let erreurListe = $state<ErreurApi | null>(null);
	let choisie = $state<string | null>(null);

	// Détail de la proposition choisie : chaque partie se charge et échoue séparément.
	let brouillon = $state<Brouillon | null>(null);
	let erreurBrouillon = $state<ErreurApi | null>(null);
	let pages = $state<PageImage[] | null>(null);
	let erreurPages = $state<ErreurApi | null>(null);
	let doublons = $state<Doublon[] | null>(null);
	let erreurDoublons = $state<ErreurApi | null>(null);
	let chargement = $state(false);
	let numeroPage = $state(1);
	let imageEnErreur = $state(false);
	/** Compte les chargements : une réponse d'une sélection périmée est ignorée. */
	let generation = 0;

	let enCours = $state(false);
	let erreurAction = $state<ErreurApi | null>(null);
	let info = $state<{ numero: string; id: string } | null>(null);
	let motif = $state('');

	const peutAgir = $derived(ROLES_SAISIE.includes(role));
	const groupes = $derived(grouperParPiece(propositions));
	const plat = $derived(aPlat(groupes));
	const courante = $derived(propositions.find((p) => p.brouillon === choisie) ?? null);
	const pageCourante = $derived(pages?.find((p) => p.page === numeroPage) ?? null);
	const enAttente = $derived((doublons ?? []).filter((d) => d.decision === null));
	const motifOk = $derived(motifDecisionAdmis(motif));

	async function choisir(id: string | null): Promise<void> {
		choisie = id;
		const g = ++generation;
		brouillon = null;
		erreurBrouillon = null;
		pages = null;
		erreurPages = null;
		doublons = null;
		erreurDoublons = null;
		numeroPage = 1;
		imageEnErreur = false;
		erreurAction = null;
		motif = '';
		const p = propositions.find((x) => x.brouillon === id);
		const idBrouillon = id === null ? null : lireUuid(id);
		if (p === undefined || idBrouillon === null) return;
		if (typeof document !== 'undefined') {
			document.getElementById(`proposition-${idBrouillon}`)?.scrollIntoView({ block: 'nearest' });
		}
		chargement = true;
		const piece = p.piece === null ? null : lireUuid(p.piece);
		async function lire<T>(
			travail: () => Promise<T>,
			poser: (v: T) => void,
			echec: (e: ErreurApi) => void
		): Promise<void> {
			try {
				const v = await travail();
				if (g === generation) poser(v);
			} catch (e) {
				if (!(e instanceof ErreurApi)) throw e;
				if (g === generation) echec(e);
			}
		}
		await Promise.all([
			lire(
				() => lireBrouillon(api, cabinet, dossier, idBrouillon),
				(v) => (brouillon = v),
				(e) => (erreurBrouillon = e)
			),
			...(piece === null
				? []
				: [
						lire(
							() => listerPages(api, cabinet, dossier, piece),
							(v) => (pages = v),
							(e) => (erreurPages = e)
						),
						lire(
							() => listerDoublons(api, cabinet, dossier, piece),
							(v) => (doublons = v),
							(e) => (erreurDoublons = e)
						)
					])
		]);
		if (g === generation) chargement = false;
	}

	onMount(() => {
		if (plat.length > 0) void choisir(plat[0].brouillon);
	});

	function deplacer(delta: 1 | -1): void {
		const i = voisine(plat, choisie, delta);
		if (i >= 0) void choisir(plat[i].brouillon);
	}

	async function chargerSuite(): Promise<void> {
		if (suivant === null) return;
		erreurListe = null;
		try {
			const page = await listerFile(api, cabinet, dossier, suivant);
			const connus = new Set(propositions.map((p) => p.brouillon));
			propositions = [
				...propositions,
				...page.propositions.filter((p) => !connus.has(p.brouillon))
			];
			suivant = page.suivant ?? null;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurListe = e;
		}
	}

	async function agir(travail: () => Promise<void>): Promise<void> {
		enCours = true;
		erreurAction = null;
		info = null;
		try {
			await travail();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurAction = e;
		} finally {
			enCours = false;
		}
	}

	/** Valide l'écriture **affichée** (sa version : celle de l'écriture lue, pas de la liste). */
	function valider(): Promise<void> {
		const b = brouillon;
		if (b === null || enCours || !peutAgir) return Promise.resolve();
		return agir(async () => {
			const v = await validerBrouillon(api, cabinet, dossier, b.id, b.version);
			const i = plat.findIndex((p) => p.brouillon === b.id);
			propositions = propositions.filter((p) => p.brouillon !== b.id);
			const reste = aPlat(grouperParPiece(propositions));
			const prochain = reste[Math.min(i, reste.length - 1)]?.brouillon ?? null;
			info = { numero: v.numero, id: v.id };
			await choisir(prochain);
		});
	}

	function decider(d: Doublon, decision: DecisionPaire, conservee?: Uuid): Promise<void> {
		const p = courante;
		const piece = p?.piece == null ? null : lireUuid(p.piece);
		const idBrouillon = p === null ? null : lireUuid(p.brouillon);
		if (piece === null || idBrouillon === null || enCours || !motifOk) return Promise.resolve();
		return agir(async () => {
			await deciderDoublon(api, cabinet, dossier, piece, {
				autre: d.autre,
				couche: d.couche,
				decision,
				conservee,
				motif: motif.trim()
			});
			// L'effet (pièce jointe au brouillon, version) est relu, jamais deviné.
			const [b, liste] = await Promise.all([
				lireBrouillon(api, cabinet, dossier, idBrouillon),
				listerDoublons(api, cabinet, dossier, piece)
			]);
			brouillon = b;
			doublons = liste;
			motif = '';
			propositions = propositions.map((x) =>
				x.brouillon === b.id
					? {
							...x,
							version: b.version,
							doublons_en_attente: liste.filter((y) => y.decision === null).length
						}
					: x
			);
		});
	}

	function surClavier(e: KeyboardEvent): void {
		const cible = e.target instanceof HTMLElement ? e.target : null;
		const surChamp =
			cible !== null &&
			(cible.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(cible.tagName));
		const action = actionFile({
			key: e.key,
			ctrlKey: e.ctrlKey,
			metaKey: e.metaKey,
			altKey: e.altKey,
			shiftKey: e.shiftKey,
			isComposing: e.isComposing,
			surChamp
		});
		if (action === null) return;
		e.preventDefault();
		if (action === 'suivante') deplacer(1);
		else if (action === 'precedente') deplacer(-1);
		else if (action === 'page-suivante') allerPage(numeroPage + 1);
		else if (action === 'page-precedente') allerPage(numeroPage - 1);
		else if (action === 'valider') void valider();
		else if (action === 'corriger' && peutAgir && choisie !== null) {
			void goto(resolve(`saisie/?cabinet=${cabinet}&dossier=${dossier}&brouillon=${choisie}`));
		}
	}

	function allerPage(n: number): void {
		if (pages !== null && pages.some((p) => p.page === n)) {
			numeroPage = n;
			imageEnErreur = false;
		}
	}

	const sens = (s: string): string => (s === 'debit' ? 'Débit' : 'Crédit');
</script>

<svelte:window onkeydown={surClavier} />

<p class="aide" id="aide-clavier">
	Raccourcis : <kbd>j</kbd> / <kbd>k</kbd> (ou ↓ / ↑) proposition suivante ou précédente,
	<kbd>[</kbd> / <kbd>]</kbd> page de l’image, <kbd>c</kbd> corriger, <kbd>Ctrl</kbd>+<kbd>
		Entrée
	</kbd> valider l’écriture affichée.
</p>

{#if info}
	<div class="message message-succes" role="status">
		<p>
			Écriture validée sous le numéro
			<a href={resolve(`ecriture/?cabinet=${cabinet}&dossier=${dossier}&ecriture=${info.id}`)}>
				{info.numero}
			</a>.
		</p>
	</div>
{/if}
{#if erreurAction}
	<MessageMetier erreur={erreurAction} contexte="L’action a échoué." />
	{#if erreurAction.statut === 409}
		<p class="aide">
			La proposition a peut-être changé : <a
				href={resolve(`file-validation/?cabinet=${cabinet}&dossier=${dossier}`)}
				data-sveltekit-reload
			>
				recharger la file
			</a>.
		</p>
	{/if}
{/if}

{#if plat.length === 0}
	<p>Aucune proposition de l’IA n’attend de validation.</p>
{:else}
	<div class="file">
		<nav class="liste" aria-label="Propositions de l’IA, groupées par pièce">
			{#each groupes as g, n (g.piece ?? 'sans-piece')}
				<section aria-labelledby={`groupe-${n}`}>
					<h2 id={`groupe-${n}`}>
						{g.piece === null ? 'Sans pièce' : `Pièce ${n + 1}`}
						<span class="detail">
							({g.propositions.length} proposition{g.propositions.length > 1 ? 's' : ''})
						</span>
					</h2>
					<ul>
						{#each g.propositions as p (p.brouillon)}
							<li>
								<button
									type="button"
									id={`proposition-${p.brouillon}`}
									class="ligne"
									aria-current={p.brouillon === choisie ? 'true' : undefined}
									onclick={() => choisir(p.brouillon)}
								>
									<span class="ligne-titre">{p.libelle}</span>
									<span class="detail">
										{afficherDate(p.date, regional)} · {p.journal} · {formaterMontant(
											p.total_debit,
											regional
										)}
									</span>
									<span class="badges">
										<span class={`badge niveau-${classeNiveau(p.niveau)}`}>
											{libelleNiveau(p.niveau)}
										</span>
										{#if p.alertes.length > 0}
											<span class="badge">
												{p.alertes.length} alerte{p.alertes.length > 1 ? 's' : ''}
											</span>
										{/if}
										{#if p.doublons_en_attente > 0}
											<span class="badge">Doublon à décider</span>
										{/if}
										{#if p.a_revoir}<span class="badge">À revoir</span>{/if}
									</span>
								</button>
							</li>
						{/each}
					</ul>
				</section>
			{/each}
			{#if erreurListe}
				<MessageErreur erreur={erreurListe} contexte="La suite n’a pas pu être chargée." />
			{/if}
			{#if suivant !== null}
				<p>
					<button type="button" class="bouton bouton-secondaire" onclick={chargerSuite}>
						Charger la suite
					</button>
				</p>
			{/if}
		</nav>

		<section class="detail-zone" aria-label="Proposition choisie" aria-busy={chargement}>
			{#if courante === null}
				<p>Choisissez une proposition dans la liste.</p>
			{:else}
				<div class="cote-a-cote">
					<div class="visionneuse">
						<h2>Pièce</h2>
						{#if courante.piece === null}
							<p>Cette proposition n’a pas de pièce.</p>
						{:else if erreurPages}
							<MessageErreur
								erreur={erreurPages}
								contexte="Les images n’ont pas pu être chargées."
							/>
						{:else if pages === null}
							<p role="status">Chargement des images…</p>
						{:else if pageCourante === null}
							<p>
								Aucune image rasterisée n’est disponible pour cette pièce (document texte, pièce non
								analysée ou images purgées).
							</p>
						{:else}
							{@const piece = lireUuid(courante.piece)}
							{#if piece !== null}
								<div class="pagination" role="group" aria-label="Pages de la pièce">
									<button
										type="button"
										class="bouton bouton-secondaire"
										onclick={() => allerPage(numeroPage - 1)}
										disabled={numeroPage <= 1}
									>
										Page précédente
									</button>
									<span role="status">Page {numeroPage} sur {pages.length}</span>
									<button
										type="button"
										class="bouton bouton-secondaire"
										onclick={() => allerPage(numeroPage + 1)}
										disabled={numeroPage >= pages.length}
									>
										Page suivante
									</button>
								</div>
								{#if imageEnErreur}
									<p class="message message-erreur" role="alert">
										Cette image n’a pas pu être affichée (absente, altérée ou accès refusé).
									</p>
								{:else}
									<img
										class="page"
										src={adresseImage(cabinet, dossier, piece, numeroPage)}
										alt={`Page ${numeroPage} de la pièce de la proposition « ${courante.libelle} »`}
										width={pageCourante.largeur}
										height={pageCourante.hauteur}
										onerror={() => (imageEnErreur = true)}
									/>
								{/if}
							{/if}
						{/if}
					</div>

					<div class="ecriture">
						<h2>Écriture proposée</h2>
						{#if erreurBrouillon}
							<MessageMetier
								erreur={erreurBrouillon}
								contexte="L’écriture n’a pas pu être chargée."
							/>
						{:else if brouillon === null}
							<p role="status">Chargement de l’écriture…</p>
						{:else}
							<p>
								<strong>{brouillon.libelle}</strong><br />
								<span class="detail">
									{afficherDate(brouillon.date, regional)} · journal {brouillon.journal}
								</span>
							</p>
							<table>
								<caption class="visuellement-cache">Lignes de l’écriture proposée</caption>
								<thead>
									<tr>
										<th scope="col">Compte</th>
										<th scope="col">Sens</th>
										<th scope="col" class="num">Montant</th>
									</tr>
								</thead>
								<tbody>
									{#each brouillon.lignes as l (l.position)}
										<tr>
											<td class="mono">{l.compte}</td>
											<td>{sens(l.sens)}</td>
											<td class="num">{formaterMontant(l.montant, regional)}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						{/if}

						<h2>Confiance</h2>
						<p>
							Niveau :
							<span class={`badge niveau-${classeNiveau(courante.niveau)}`}>
								{libelleNiveau(courante.niveau)}
							</span>
							{#if courante.origine_imputation !== null}
								<span class="detail">
									· imputation d’après : {libelleOrigine(courante.origine_imputation)}
								</span>
							{/if}
						</p>
						{#if courante.raisons.length > 0}
							<p class="titre-liste" id="titre-raisons">Raisons</p>
							<ul aria-labelledby="titre-raisons">
								{#each courante.raisons as r (r)}<li>{libelleRaison(r)}</li>{/each}
							</ul>
						{/if}
						{#if courante.alertes.length > 0}
							<p class="titre-liste" id="titre-alertes">Alertes</p>
							<ul aria-labelledby="titre-alertes" class="alertes">
								{#each courante.alertes as a (a)}<li>{libelleAlerte(a)}</li>{/each}
							</ul>
						{/if}
						{#if courante.etat_piece !== null}
							<p class="detail">Pièce : {libelleEtatPiece(courante.etat_piece)}</p>
						{/if}
						{#if !courante.eligible_lot && courante.motifs_ineligibilite.length > 0}
							<details>
								<summary>Pourquoi pas dans le lot des « élevés » ?</summary>
								<ul>
									{#each courante.motifs_ineligibilite as m (m)}
										<li>{libelleMotifIneligibilite(m)}</li>
									{/each}
								</ul>
							</details>
						{/if}

						<h2>Doublons proposés</h2>
						{#if courante.piece === null}
							<p>Aucun.</p>
						{:else if erreurDoublons}
							<MessageErreur
								erreur={erreurDoublons}
								contexte="Les doublons n’ont pas pu être chargés."
							/>
						{:else if doublons === null}
							<p role="status">Chargement…</p>
						{:else if doublons.length === 0}
							<p>Aucun.</p>
						{:else}
							<ul class="doublons">
								{#each doublons as d (`${d.autre}-${d.couche}`)}
									<li>
										<p>
											{libelleProposition(d.proposition)} avec une autre pièce du dossier
											<span class="detail">
												(couche {d.couche} : {libelleMotifDoublon(d.motif)})
											</span>
										</p>
										{#if d.decision !== null}
											<p><strong>{libelleDecision(d.decision.decision)}</strong></p>
										{:else if peutAgir}
											{@const autre = d.autre}
											{@const ici = courante.piece === null ? null : lireUuid(courante.piece)}
											<div class="actions" role="group" aria-label="Décision sur ce doublon">
												{#if d.proposition === 'fusion' && ici !== null}
													<button
														type="button"
														class="bouton"
														disabled={!motifOk || enCours}
														onclick={() => decider(d, 'fusion', ici)}
													>
														Confirmer la fusion (garder cette pièce)
													</button>
													<button
														type="button"
														class="bouton"
														disabled={!motifOk || enCours}
														onclick={() => decider(d, 'fusion', autre)}
													>
														Confirmer la fusion (garder l’autre pièce)
													</button>
												{:else if d.proposition === 'lien'}
													<button
														type="button"
														class="bouton"
														disabled={!motifOk || enCours}
														onclick={() => decider(d, 'lien')}
													>
														Confirmer le lien
													</button>
												{/if}
												<button
													type="button"
													class="bouton bouton-secondaire"
													disabled={!motifOk || enCours}
													onclick={() => decider(d, 'distinct')}
												>
													Refuser : documents distincts
												</button>
											</div>
										{/if}
									</li>
								{/each}
							</ul>
							{#if peutAgir && enAttente.length > 0}
								<div class="champ">
									<label for="motif-doublon">Motif de la décision (obligatoire)</label>
									<input
										id="motif-doublon"
										type="text"
										autocomplete="off"
										maxlength={MOTIF_DECISION_MAX}
										bind:value={motif}
									/>
								</div>
							{/if}
						{/if}

						<div class="actions" role="group" aria-label="Actions sur la proposition">
							{#if peutAgir}
								<button
									type="button"
									class="bouton"
									disabled={brouillon === null || enCours}
									onclick={valider}
								>
									Valider l’écriture
								</button>
								<a
									class="bouton bouton-secondaire"
									href={resolve(
										`saisie/?cabinet=${cabinet}&dossier=${dossier}&brouillon=${courante.brouillon}`
									)}
								>
									Corriger
								</a>
								<!--
									« Rejeter » et « Retraiter » n'ont pas encore de route (PR 16a-4) : emplacements
									désactivés, sans appel d'API. À brancher quand la 16a-4 sera fusionnée.
								-->
								<button
									type="button"
									class="bouton bouton-secondaire"
									disabled
									title="Pas encore disponible"
								>
									Rejeter
								</button>
								<button
									type="button"
									class="bouton bouton-secondaire"
									disabled
									title="Pas encore disponible"
								>
									Retraiter
								</button>
							{/if}
						</div>
					</div>
				</div>
			{/if}
		</section>
	</div>
{/if}

<style>
	.file {
		display: grid;
		gap: var(--espace-4);
		grid-template-columns: 1fr;
	}

	@media (min-width: 64rem) {
		.file {
			grid-template-columns: minmax(16rem, 22rem) 1fr;
			align-items: start;
		}
	}

	.liste h2 {
		font-size: var(--taille-base);
		margin: var(--espace-3) 0 var(--espace-1);
	}

	.liste ul {
		list-style: none;
		margin: 0;
		padding: 0;
	}

	.ligne {
		display: flex;
		flex-direction: column;
		gap: var(--espace-1);
		width: 100%;
		min-height: var(--cible-min);
		padding: var(--espace-2);
		text-align: left;
		background: transparent;
		border: 1px solid var(--couleur-separateur);
		border-radius: var(--rayon);
		color: inherit;
		font: inherit;
		cursor: pointer;
	}

	.ligne[aria-current='true'] {
		border-color: var(--couleur-accent, currentColor);
		border-width: 2px;
	}

	.ligne-titre {
		font-weight: 600;
		overflow-wrap: anywhere;
	}

	.cote-a-cote {
		display: grid;
		gap: var(--espace-4);
		grid-template-columns: 1fr;
	}

	@media (min-width: 80rem) {
		.cote-a-cote {
			grid-template-columns: 1fr 1fr;
			align-items: start;
		}
	}

	.page {
		max-width: 100%;
		height: auto;
		border: 1px solid var(--couleur-separateur);
		background: #fff;
	}

	.pagination,
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: var(--espace-2);
		margin-bottom: var(--espace-2);
	}

	.badges {
		display: flex;
		flex-wrap: wrap;
		gap: var(--espace-1);
	}

	.badge {
		display: inline-block;
		border: 1px solid currentColor;
		border-radius: var(--rayon);
		padding: 0 var(--espace-2);
		font-size: var(--taille-petite);
	}

	.niveau-faible {
		color: var(--couleur-erreur);
	}

	.num {
		text-align: right;
		font-variant-numeric: tabular-nums;
	}

	.titre-liste {
		margin-bottom: 0;
		font-weight: 600;
	}

	.alertes li {
		overflow-wrap: anywhere;
	}

	kbd {
		border: 1px solid var(--couleur-separateur);
		border-radius: var(--rayon);
		padding: 0 var(--espace-1);
		font-family: inherit;
	}

	.doublons {
		list-style: none;
		padding: 0;
	}
</style>
